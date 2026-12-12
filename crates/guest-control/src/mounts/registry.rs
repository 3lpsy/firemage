use firemage_guest_control_protocol::{Binding as Definition, Config};
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_types::GuestAttachmentConfig;
use std::{
    collections::BTreeMap,
    fs::File,
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(crate) struct Binding {
    pub(super) definition: GuestAttachmentConfig,
    pub(super) generation: u64,
    pub(super) directory: File,
    pub(super) epoch: AtomicU64,
    pub(super) active: AtomicBool,
    pub(super) gate: Mutex<()>,
    pub(super) failure: Mutex<Option<String>>,
    pub(super) flush: super::flush::Flush,
}
impl Binding {
    pub(super) fn endpoint(&self) -> io::Result<FilesystemEndpoint> {
        self.endpoint_without_identity()?.with_root_identity()
    }
    pub(super) fn endpoint_without_identity(&self) -> io::Result<FilesystemEndpoint> {
        FilesystemEndpoint::from_directory(
            self.directory.try_clone()?.into(),
            self.definition.limits.clone(),
            self.definition.attachment.permissions.clone(),
        )?
        .with_link_root(std::path::Path::new(&self.definition.attachment.guest_path))?
        .with_filters(&self.definition.include, &self.definition.ignore)
        .map(|endpoint| endpoint.with_audit_interval(super::audit::interval()))
    }
}

pub(crate) struct Registry {
    pub(super) bindings: Mutex<BTreeMap<String, Arc<Binding>>>,
    pub(crate) progress: Arc<crate::mount_progress::ProgressView>,
    pub(crate) run: OnceLock<Arc<crate::mount_run::RunControl>>,
    pub(super) views: OnceLock<super::read_only::Views>,
}
impl Registry {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            bindings: Mutex::new(BTreeMap::new()),
            progress: crate::mount_progress::ProgressView::new()?,
            run: OnceLock::new(),
            views: OnceLock::new(),
        }))
    }
    pub(crate) fn bindings(&self) -> Vec<Arc<Binding>> {
        self.bindings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|binding| binding.active.load(Ordering::Acquire))
            .cloned()
            .collect()
    }
    pub(crate) fn definitions(&self) -> Vec<Definition> {
        self.bindings()
            .iter()
            .map(|binding| Definition {
                generation: binding.generation,
                config: binding.definition.clone(),
            })
            .collect()
    }
    pub(crate) fn adopt_flush(&self, run_token: &str) {
        for binding in self.bindings() {
            binding.flush.adopt(run_token);
        }
    }
    pub(crate) fn get(&self, id: &str) -> io::Result<Arc<Binding>> {
        let binding = self
            .bindings
            .lock()
            .map_err(|_| io::Error::other("mount registry lock failed"))?
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("unknown mount attachment"))?;
        if !binding.active.load(Ordering::Acquire) {
            return Err(io::Error::other(
                binding
                    .failure
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone()
                    .unwrap_or_else(|| "mount binding is inactive".into()),
            ));
        }
        Ok(binding)
    }
    pub(crate) fn replace(&self, definitions: Vec<Definition>) -> io::Result<()> {
        self.replace_using(definitions, &mut super::root_permissions::System)
    }
    pub(crate) fn prepare_read_only(&self, definitions: &[Definition]) -> io::Result<()> {
        Config {
            mounts: definitions.to_vec(),
            ..Config::default()
        }
        .ensure_valid()?;
        let views = super::read_only::Views::prepare(definitions)?;
        self.views
            .set(views)
            .map_err(|_| io::Error::other("read-only views were already prepared"))
    }
    pub(crate) fn ensure_read_only_current(&self) -> io::Result<()> {
        if let Some(views) = self.views.get() {
            views.validate(&super::mountinfo::Snapshot::read()?)?;
        }
        Ok(())
    }
    pub(crate) fn replace_using(
        &self,
        definitions: Vec<Definition>,
        operations: &mut impl super::root_permissions::Operations,
    ) -> io::Result<()> {
        Config {
            mounts: definitions.clone(),
            ..Config::default()
        }
        .ensure_valid()?;
        let mut current = self
            .bindings
            .lock()
            .map_err(|_| io::Error::other("mount registry lock failed"))?;
        if let Some(views) = self.views.get() {
            views.ensure_bindings(&definitions)?;
        } else if definitions
            .iter()
            .any(|binding| binding.config.attachment.is_guest_read_only())
        {
            return Err(io::Error::other(
                "read-only guest mounts require preparation before workload boot",
            ));
        }
        let result =
            super::replacement::replace(&mut current, definitions, operations, self.views.get());
        let progress = current
            .values()
            .map(|binding| {
                (
                    Definition {
                        generation: binding.generation,
                        config: binding.definition.clone(),
                    },
                    binding.active.load(Ordering::Acquire),
                )
            })
            .collect::<Vec<_>>();
        drop(current);
        if let Some(run) = self.run.get() {
            run.replace_bindings(&progress)?;
        }
        result
    }
    #[cfg(test)]
    pub(crate) fn fenced_endpoint_for_test(
        &self,
        id: &str,
    ) -> io::Result<impl firemage_mount_sync::Endpoint> {
        let binding = self.get(id)?;
        Ok(super::endpoint::Fenced {
            epoch: binding.epoch.load(Ordering::Acquire),
            endpoint: binding.endpoint()?,
            binding,
            run: self.run.get().cloned(),
        })
    }
    pub(crate) fn missing(&self) -> Vec<String> {
        self.bindings
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .filter(|binding| !binding.active.load(Ordering::Acquire))
            .filter_map(|binding| {
                binding
                    .failure
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone()
            })
            .collect()
    }
}
