use super::terminal::Terminal;
use firemage_guest_control_protocol::{Command, Request, Response, Status};
use std::{collections::VecDeque, io, path::Path, sync::Arc};

pub(super) struct Control {
    pub(super) generation: u64,
    pub(super) completed: VecDeque<(Vec<u8>, Response)>,
    pub(super) mounts: Arc<crate::mounts::Registry>,
    pub(super) terminal: Terminal,
    pub(super) freezer: bool,
    pub(super) mount_listener: bool,
    pub(super) missing: Vec<String>,
    pub(super) usb: Arc<crate::usb::Registry>,
}

impl Control {
    pub(super) fn status(&self) -> Status {
        self.status_with_managed(Path::new("/run/firemage-mounts/managed").is_file())
    }
    fn status_with_managed(&self, managed: bool) -> Status {
        let mut missing = self.missing.clone();
        missing.extend(self.mounts.missing());
        if self.freezer && !managed {
            missing.push("Workload has not entered the managed freezer; live mounts require an init that uses the managed workload wrapper".into());
        }
        missing.truncate(16);
        Status {
            generation: self.generation,
            freezer: self.freezer && self.mount_listener && managed,
            terminal: self.terminal.is_enabled(),
            terminal_available: self.terminal.available,
            mounts: self.mounts.definitions(),
            missing,
        }
    }
    fn status_using(&self, managed: Option<bool>) -> Status {
        managed.map_or_else(
            || self.status(),
            |managed| self.status_with_managed(managed),
        )
    }
    pub(super) fn apply(&mut self, request: Request, bytes: Vec<u8>) -> Response {
        self.apply_using(request, bytes, None, &mut crate::mounts::RootSystem)
    }
    // Keep replies/cache handling identical when native tests inject root metadata failures.
    pub(super) fn apply_using(
        &mut self,
        request: Request,
        bytes: Vec<u8>,
        managed: Option<bool>,
        operations: &mut impl crate::mounts::RootOperations,
    ) -> Response {
        if let Some((last, response)) = self.completed.iter().find(|(_, response)| {
            !request.command.is_mount_v2() && response.request_id == request.request_id
        }) {
            let mut response = response.clone();
            response.status = self.status_using(managed);
            if response.usb.is_some() {
                response.usb = Some(self.usb.status());
            }
            if last != &bytes {
                response.error = Some("guest control request ID was reused".into());
            }
            return response;
        }
        let result = self.execute(&request, managed, operations);
        let response = Response {
            version: request.version,
            request_id: request.request_id,
            status: if request.command.is_mount_v2() {
                Status {
                    generation: self.generation,
                    ..Default::default()
                }
            } else {
                self.status_using(managed)
            },
            usb: request.command.is_usb().then(|| self.usb.status()),
            shutdown: None,
            mount_capabilities: matches!(request.command, Command::MountCapabilities)
                .then(firemage_guest_control_protocol::MountCapabilities::current),
            mount_progress: request
                .command
                .is_mount_v2()
                .then(|| self.mounts.progress.status().unwrap_or_default()),
            error: result
                .err()
                .map(|error| error.to_string().chars().take(1024).collect()),
        };
        // Environment pushes are idempotent and must not evict retryable mount or terminal replies.
        if response.error.is_none()
            && !request.command.is_read_only()
            && !request.command.is_generation_neutral()
            && !request.command.is_mount_v2()
        {
            if self.completed.len() == 16 {
                self.completed.pop_front();
            }
            self.completed.push_back((bytes, response.clone()));
        }
        response
    }
    fn execute(
        &mut self,
        request: &Request,
        managed: Option<bool>,
        operations: &mut impl crate::mounts::RootOperations,
    ) -> io::Result<()> {
        match &request.command {
            Command::Status | Command::MountCapabilities | Command::MountStatus => return Ok(()),
            Command::ShutdownCapabilities | Command::Shutdown => {
                return Err(io::Error::other(
                    "shutdown requires the dedicated control handler",
                ));
            }
            Command::Credentials { projections } => {
                let git = crate::credentials::replace(projections)?;
                self.terminal.overlay.credentials(git);
                return Ok(());
            }
            Command::HardwareEnvironment { values } => {
                self.terminal.overlay.replace(values.clone());
                return Ok(());
            }
            _ => {}
        }
        if request.expected_generation != self.generation {
            return Err(io::Error::other("stale guest control generation"));
        }
        let mutation = matches!(
            request.command,
            Command::ReplaceMounts { .. } | Command::RenewMount { .. } | Command::Terminal { .. }
        );
        if mutation
            && request.generation
                != self
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("guest control generation exhausted"))?
        {
            return Err(io::Error::other("invalid guest control generation"));
        }
        if self.apply_mount_command(&request.command)?.is_some() {
            return Ok(());
        }
        match &request.command {
            Command::Status
            | Command::ShutdownCapabilities
            | Command::Shutdown
            | Command::MountCapabilities
            | Command::MountStatus
            | Command::HardwareEnvironment { .. }
            | Command::Credentials { .. } => {}
            Command::AdoptRun { .. }
            | Command::ReleaseBoot { .. }
            | Command::SuspendRun { .. }
            | Command::ResumeRun { .. }
            | Command::AbortSuspension { .. }
            | Command::MountFailure { .. } => unreachable!("mount commands were handled"),
            Command::RenewMount {
                run_token,
                mount_id,
                expected_binding_generation,
                binding_generation,
            } => {
                self.mounts.renew(
                    run_token,
                    mount_id,
                    *expected_binding_generation,
                    *binding_generation,
                )?;
            }
            Command::ReplaceMounts { bindings } => {
                if !self.status_using(managed).freezer {
                    return Err(io::Error::other(
                        "this boot did not enter the managed workload freezer",
                    ));
                }
                self.mounts.replace_using(bindings.clone(), operations)?;
            }
            Command::Terminal { config } => {
                let mut config = config.clone();
                if let Some(config) = config.as_mut() {
                    config.mount_freezer = self.freezer;
                }
                self.terminal.apply(config)?;
            }
            Command::Freeze if self.mounts.run.get().is_some() => {
                return Err(io::Error::other(
                    "managed mount freezer requires an operation owner",
                ));
            }
            Command::Thaw if self.mounts.run.get().is_some() => {
                return Err(io::Error::other(
                    "managed mount thaw requires its operation owner",
                ));
            }
            Command::Freeze => crate::mounts::freeze(true)?,
            Command::Thaw => crate::mounts::freeze(false)?,
            Command::Ready => {
                if self.mounts.run.get().is_some() {
                    return Err(io::Error::other(
                        "managed mount boot requires version 2 ReleaseBoot",
                    ));
                }
                crate::mounts::ready()?;
                crate::mounts::freeze(false)?;
            }
            Command::UsbCapabilities | Command::UsbStatus => {}
            Command::UsbPrepare(request) => self.usb.prepare(request.clone())?,
            Command::UsbDetach {
                attachment,
                generation,
            } => self.usb.detach(*attachment, *generation)?,
        }
        if mutation {
            self.generation = request.generation;
        }
        Ok(())
    }
}
