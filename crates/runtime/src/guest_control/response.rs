use anyhow::{Result, ensure};
use firemage_guest_control_protocol::{Command, Config, MAX_BINDINGS, Request, Response};

// Complete reply rejection remains terminal even when its original cause is an I/O error.
#[derive(Debug)]
pub(crate) struct InvalidControlReply(anyhow::Error);

impl InvalidControlReply {
    pub(crate) fn new(error: anyhow::Error) -> Self {
        Self(error)
    }

    pub(crate) fn rejection(&self) -> Option<&str> {
        self.0
            .downcast_ref::<ControlRejection>()
            .map(|error| error.0.as_str())
    }
}

#[derive(Debug)]
struct ControlRejection(String);

impl std::fmt::Display for ControlRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "guest control: {}", self.0)
    }
}

impl std::error::Error for ControlRejection {}

impl std::fmt::Display for InvalidControlReply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "invalid guest control reply: {}", self.0)
    }
}

impl std::error::Error for InvalidControlReply {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

/// Guest replies describe capability only; malformed or mismatched replies never advance host state.
pub(super) fn ensure_valid(request: &Request, response: &Response) -> Result<()> {
    ensure!(
        response.version == request.version && response.request_id == request.request_id,
        "guest control response does not match request"
    );
    ensure!(
        response.status.mounts.len() <= MAX_BINDINGS && response.status.missing.len() <= 16,
        "guest capability response exceeds limits"
    );
    Config {
        generation: response.status.generation,
        mounts: response.status.mounts.clone(),
        terminal: None,
    }
    .ensure_valid()?;
    ensure!(
        response
            .status
            .missing
            .iter()
            .all(|reason| { reason.len() <= 1024 && !reason.chars().any(char::is_control) }),
        "invalid guest capability reason"
    );
    if let Some(usb) = &response.usb {
        ensure!(request.command.is_usb(), "unexpected guest USB response");
        usb.ensure_valid()?;
    }
    ensure!(
        response.shutdown.is_none() || matches!(request.command, Command::ShutdownCapabilities),
        "unexpected guest shutdown capability response"
    );
    ensure!(
        request.command.is_mount_v2()
            || (response.mount_capabilities.is_none() && response.mount_progress.is_none()),
        "unexpected mount-control capability response"
    );
    if request.command.is_mount_v2() {
        response
            .mount_progress
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("guest helper lacks current mount progress"))?
            .ensure_valid()
            .map_err(anyhow::Error::msg)?;
        if matches!(request.command, Command::MountCapabilities) {
            response
                .mount_capabilities
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("guest helper lacks current mount control"))?
                .ensure_valid()?;
        } else {
            ensure!(
                response.mount_capabilities.is_none(),
                "unexpected mount-control capability response"
            );
        }
    }
    if let Some(error) = &response.error {
        let error: String = error
            .chars()
            .filter(|c| !c.is_control())
            .take(1024)
            .collect();
        return Err(ControlRejection(error).into());
    }
    ensure!(
        !matches!(request.command, Command::ShutdownCapabilities) || response.shutdown.is_some(),
        "guest helper lacks shutdown capabilities"
    );
    ensure!(
        !request.command.is_usb() || response.usb.is_some(),
        "guest helper does not support raw USB; restart with a compatible helper"
    );
    // Generation-neutral commands apply at whatever generation the guest holds.
    if !request.command.is_generation_neutral()
        && (request.command.is_usb() || !request.command.is_read_only())
    {
        // Raw attachment generations do not replace the mount/terminal control generation.
        let expected = if request.command.is_usb() {
            request.expected_generation
        } else {
            request.generation
        };
        ensure!(
            response.status.generation == expected,
            "guest control generation was not applied"
        );
    }
    Ok(())
}
