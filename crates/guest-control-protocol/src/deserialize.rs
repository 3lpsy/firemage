use crate::{Binding, Command};
use firemage_guest_protocol::TerminalConfig;
use serde::{Deserialize, Deserializer};

// Empty struct variants reject unexpected fields; serde's unit variants ignore them.
#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum StrictCommand {
    Credentials {
        projections: crate::CredentialProjections,
    },
    Status {},
    ShutdownCapabilities {},
    Shutdown {},
    MountCapabilities {},
    MountStatus {},
    AdoptRun {
        run_token: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    ReleaseBoot {
        run_token: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    SuspendRun {
        run_token: String,
        freeze_id: String,
    },
    ResumeRun {
        run_token: String,
        freeze_id: String,
    },
    AbortSuspension {
        run_token: String,
        freeze_id: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    MountFailure {
        run_token: String,
        mount_id: String,
        binding_generation: u64,
        code: firemage_mount_types::MountErrorCode,
    },
    RenewMount {
        run_token: String,
        mount_id: String,
        expected_binding_generation: u64,
        binding_generation: u64,
    },
    ReplaceMounts {
        bindings: Vec<Binding>,
    },
    Terminal {
        config: Option<TerminalConfig>,
    },
    Freeze {},
    Thaw {},
    Ready {},
    UsbCapabilities {},
    UsbPrepare(crate::UsbPrepare),
    UsbDetach {
        attachment: uuid::Uuid,
        generation: u64,
    },
    UsbStatus {},
    HardwareEnvironment {
        values: std::collections::BTreeMap<String, Option<String>>,
    },
}
impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match StrictCommand::deserialize(deserializer)? {
            StrictCommand::Credentials { projections } => Self::Credentials { projections },
            StrictCommand::Status {} => Self::Status,
            StrictCommand::ShutdownCapabilities {} => Self::ShutdownCapabilities,
            StrictCommand::Shutdown {} => Self::Shutdown,
            StrictCommand::MountCapabilities {} => Self::MountCapabilities,
            StrictCommand::MountStatus {} => Self::MountStatus,
            StrictCommand::AdoptRun {
                run_token,
                bindings,
            } => Self::AdoptRun {
                run_token,
                bindings,
            },
            StrictCommand::ReleaseBoot {
                run_token,
                bindings,
            } => Self::ReleaseBoot {
                run_token,
                bindings,
            },
            StrictCommand::SuspendRun {
                run_token,
                freeze_id,
            } => Self::SuspendRun {
                run_token,
                freeze_id,
            },
            StrictCommand::ResumeRun {
                run_token,
                freeze_id,
            } => Self::ResumeRun {
                run_token,
                freeze_id,
            },
            StrictCommand::AbortSuspension {
                run_token,
                freeze_id,
                bindings,
            } => Self::AbortSuspension {
                run_token,
                freeze_id,
                bindings,
            },
            StrictCommand::MountFailure {
                run_token,
                mount_id,
                binding_generation,
                code,
            } => Self::MountFailure {
                run_token,
                mount_id,
                binding_generation,
                code,
            },
            StrictCommand::RenewMount {
                run_token,
                mount_id,
                expected_binding_generation,
                binding_generation,
            } => Self::RenewMount {
                run_token,
                mount_id,
                expected_binding_generation,
                binding_generation,
            },
            StrictCommand::ReplaceMounts { bindings } => Self::ReplaceMounts { bindings },
            StrictCommand::Terminal { config } => Self::Terminal { config },
            StrictCommand::Freeze {} => Self::Freeze,
            StrictCommand::Thaw {} => Self::Thaw,
            StrictCommand::Ready {} => Self::Ready,
            StrictCommand::UsbCapabilities {} => Self::UsbCapabilities,
            StrictCommand::UsbPrepare(prepare) => Self::UsbPrepare(prepare),
            StrictCommand::UsbDetach {
                attachment,
                generation,
            } => Self::UsbDetach {
                attachment,
                generation,
            },
            StrictCommand::UsbStatus {} => Self::UsbStatus,
            StrictCommand::HardwareEnvironment { values } => Self::HardwareEnvironment { values },
        })
    }
}
