use crate::{
    control::{Command, Reply},
    service::{Attachment, Service},
    source::TrackedSource,
};
use firemage_mount_sync::FilteredEndpoint;
use std::{io, os::fd::OwnedFd, sync::atomic::Ordering};
impl Service {
    pub(crate) fn command(&mut self, command: Command, fd: Option<OwnedFd>) -> io::Result<Reply> {
        self.configure_context();
        match command {
            Command::Source {
                binding,
                epoch,
                identity,
                rebind,
            } => {
                if epoch <= self.source_epoch {
                    return Err(io::Error::other("stale remote source lease"));
                }
                if identity
                    .as_deref()
                    .is_some_and(|identity| !firemage_mount_types::is_tree_identity(identity))
                {
                    return Err(io::Error::other("invalid mount source identity"));
                }
                self.coordinator
                    .ensure_source_identity(identity.as_deref(), rebind)?;
                self.source.take();
                self.source_epoch = epoch;
                let endpoint = self.endpoint(fd, binding, epoch)?;
                self.source_failed.store(false, Ordering::Release);
                self.source = Some(Box::new(TrackedSource {
                    endpoint: FilteredEndpoint::with_filters(
                        endpoint,
                        &self.definition.include,
                        &self.definition.ignore,
                    )?,
                    failed: self.source_failed.clone(),
                }));
                Ok(Reply::Done)
            }
            Command::Attach {
                id,
                generation,
                binding,
                epoch,
                direction,
            } => {
                if id.is_empty()
                    || id.len() > 128
                    || (self.attachments.len() >= self.definition.limits.max_streams
                        && !self.attachments.contains_key(&id))
                {
                    return Err(io::Error::other(
                        "invalid mount attachment or limit exceeded",
                    ));
                }
                let endpoint = self.endpoint(fd, binding, epoch)?;
                self.coordinator.set_binding_generation(&id, generation);
                if let Some(actor) = &self.actor {
                    actor
                        .retired
                        .lock()
                        .map_err(|_| io::Error::other("mount retirement poisoned"))?
                        .remove(&id);
                }
                self.attachments.insert(
                    id,
                    Attachment {
                        endpoint: FilteredEndpoint::with_filters(
                            endpoint,
                            &self.definition.include,
                            &self.definition.ignore,
                        )?,
                        direction,
                        frozen: false,
                        state: crate::AttachmentState::InitialActive,
                        error: None,
                        operation: None,
                        diagnostic: Default::default(),
                    },
                );
                Ok(Reply::Done)
            }
            command => {
                if fd.is_some() {
                    return Err(io::Error::other("unexpected mount descriptor"));
                }
                match command {
                    Command::Sync { id, restore } => {
                        Ok(Reply::Revision(self.managed_sync(&id, restore)?))
                    }
                    Command::FreezeSync { id } => Ok(Reply::Revision(self.freeze_sync(&id)?)),
                    Command::RenewGeneration {
                        id,
                        previous,
                        generation,
                    } => {
                        if self.attachments.contains_key(&id) {
                            return Err(io::Error::other(
                                "mount renewal requires a retired attachment",
                            ));
                        }
                        self.coordinator
                            .renew_binding_generation(&id, previous, generation)?;
                        Ok(Reply::Done)
                    }
                    Command::Forget { id } => {
                        self.coordinator.forget(&id)?;
                        Ok(Reply::Done)
                    }
                    Command::Retain { ids } => {
                        if ids.len() > 4096 || ids.iter().any(|id| id.is_empty() || id.len() > 128)
                        {
                            return Err(io::Error::other("invalid mount attachment list"));
                        }
                        self.coordinator.retain(&ids.into_iter().collect())?;
                        Ok(Reply::Done)
                    }
                    Command::Barrier { id, action } => {
                        Ok(Reply::Frozen(self.barrier(&id, action)?))
                    }
                    Command::DisconnectSource { epoch } => {
                        if epoch == self.source_epoch {
                            self.source.take();
                        }
                        Ok(Reply::Done)
                    }
                    Command::Detach { id } => {
                        self.coordinator.cancel_staging(&id)?;
                        self.attachments.remove(&id);
                        self.source_pending.remove(&id);
                        if let Some(actor) = &self.actor {
                            actor
                                .retired
                                .lock()
                                .map_err(|_| io::Error::other("mount retirement poisoned"))?
                                .remove(&id);
                        }
                        Ok(Reply::Done)
                    }
                    Command::Status => Ok(Reply::Status(Box::new(self.status()))),

                    _ => Err(io::Error::other("unexpected worker initialization")),
                }
            }
        }
    }
}
