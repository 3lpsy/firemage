use crate::{
    Binding, Command, Config, HARDWARE_VARIABLES, MAX_BINDINGS, MAX_FRAME_BYTES, Request, VERSION,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub(crate) fn bindings(bindings: &[Binding]) -> io::Result<()> {
    if bindings.len() > MAX_BINDINGS {
        return Err(io::Error::other("too many guest mount bindings"));
    }
    firemage_mount_types::ensure_guest_destinations(
        bindings.iter().map(|binding| &binding.config.attachment),
    )
    .map_err(io::Error::other)?;
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for binding in bindings {
        let config = &binding.config;
        config.attachment.ensure_valid().map_err(io::Error::other)?;
        config.limits.ensure_valid().map_err(io::Error::other)?;
        config.filter().ensure_valid().map_err(io::Error::other)?;
        if binding.generation == 0
            || !ids.insert(&config.attachment.mount_id)
            || !paths.insert(&config.attachment.guest_path)
            || config.ignore.len() > 1024
            || config.ignore.iter().any(|pattern| pattern.len() > 4096)
        {
            return Err(io::Error::other("invalid or duplicate guest mount binding"));
        }
    }
    Ok(())
}

// Only known names; values are 1-256 bytes of printable ASCII without quotes or backslashes.
fn hardware_environment(values: &BTreeMap<String, Option<String>>) -> io::Result<()> {
    let is_valid = |value: &str| {
        (1..=256).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'\'' && b != b'\\')
    };
    if values.iter().all(|(name, value)| {
        HARDWARE_VARIABLES.contains(&name.as_str()) && value.as_deref().is_none_or(is_valid)
    }) {
        Ok(())
    } else {
        Err(io::Error::other("invalid guest hardware environment"))
    }
}

impl Config {
    pub fn ensure_valid(&self) -> io::Result<()> {
        bindings(&self.mounts)?;
        if let Some(config) = &self.terminal {
            config.validate()?;
        }
        if serde_json::to_vec(self).map_err(io::Error::other)?.len() > MAX_FRAME_BYTES - 4096 {
            return Err(io::Error::other(
                "guest control configuration exceeds limit",
            ));
        }
        Ok(())
    }
}

impl Request {
    pub fn ensure_valid(&self) -> io::Result<()> {
        let version = if self.command.is_mount_v2() {
            crate::MOUNT_CONTROL_VERSION
        } else {
            VERSION
        };
        if self.version != version
            || self.request_id.is_empty()
            || self.request_id.len() > 128
            || !self
                .request_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(io::Error::other("invalid guest control request"));
        }
        match &self.command {
            Command::AbortSuspension {
                run_token,
                freeze_id,
                bindings,
            } => {
                crate::ensure_mount_run_token(run_token)?;
                crate::ensure_mount_run_token(freeze_id)?;
                crate::ensure_mount_run_bindings(bindings)?;
            }
            Command::AdoptRun {
                run_token,
                bindings,
            }
            | Command::ReleaseBoot {
                run_token,
                bindings,
            } => {
                crate::ensure_mount_run_token(run_token)?;
                crate::ensure_mount_run_bindings(bindings)?;
            }
            Command::SuspendRun {
                run_token,
                freeze_id,
            }
            | Command::ResumeRun {
                run_token,
                freeze_id,
            } => {
                crate::ensure_mount_run_token(run_token)?;
                crate::ensure_mount_run_token(freeze_id)?;
            }
            Command::MountFailure {
                run_token,
                mount_id,
                binding_generation,
                ..
            } => {
                crate::ensure_mount_run_token(run_token)?;
                if mount_id.is_empty()
                    || mount_id.len() > 128
                    || mount_id.chars().any(char::is_control)
                    || *binding_generation == 0
                {
                    return Err(io::Error::other("invalid mount failure identity"));
                }
            }
            Command::RenewMount {
                run_token,
                mount_id,
                expected_binding_generation,
                binding_generation,
            } => {
                crate::ensure_mount_run_token(run_token)?;
                if mount_id.is_empty()
                    || mount_id.len() > 128
                    || mount_id.chars().any(char::is_control)
                    || *expected_binding_generation == 0
                    || expected_binding_generation.checked_add(1) != Some(*binding_generation)
                {
                    return Err(io::Error::other("invalid mount renewal identity"));
                }
            }
            Command::ReplaceMounts { bindings: mounts } => bindings(mounts)?,
            Command::Terminal {
                config: Some(config),
            } => config.validate()?,
            Command::UsbPrepare(prepare) => prepare.ensure_valid()?,
            Command::UsbDetach {
                attachment,
                generation,
            } if attachment.is_nil() || *generation == 0 => {
                return Err(io::Error::other("invalid USB detach identity"));
            }
            Command::HardwareEnvironment { values } => hardware_environment(values)?,
            Command::Credentials { projections } => projections.ensure_valid()?,
            _ => {}
        }
        if (self.command.is_usb()
            || self.command.is_generation_neutral()
            || self.command.is_mount_v2())
            && self.generation != self.expected_generation
        {
            return Err(io::Error::other(
                "this command cannot change the guest control generation",
            ));
        }
        if serde_json::to_vec(self).map_err(io::Error::other)?.len() > MAX_FRAME_BYTES - 4096 {
            return Err(io::Error::other("guest control request exceeds limit"));
        }
        Ok(())
    }
}
