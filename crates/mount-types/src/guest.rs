use crate::{AttachmentDefinition, Limits};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "GuestAttachmentWire", into = "GuestAttachmentWire")]
pub struct GuestAttachmentConfig {
    pub attachment: AttachmentDefinition,
    pub limits: Limits,
    pub ignore: Vec<String>,
    pub include: Vec<String>,
}

// Omit the marker for legacy rules; older helpers reject it before changing bindings.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestAttachmentWire {
    attachment: AttachmentDefinition,
    limits: Limits,
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(
        default = "crate::default_include_patterns",
        skip_serializing_if = "crate::is_default_include_patterns"
    )]
    include: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    ordered_ignores: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl From<GuestAttachmentConfig> for GuestAttachmentWire {
    fn from(config: GuestAttachmentConfig) -> Self {
        Self {
            ordered_ignores: config.filter().is_ordered_ignore_required(),
            attachment: config.attachment,
            limits: config.limits,
            ignore: config.ignore,
            include: config.include,
        }
    }
}

impl TryFrom<GuestAttachmentWire> for GuestAttachmentConfig {
    type Error = String;

    fn try_from(wire: GuestAttachmentWire) -> Result<Self, Self::Error> {
        let config = Self {
            attachment: wire.attachment,
            limits: wire.limits,
            ignore: wire.ignore,
            include: wire.include,
        };
        let filter = config.filter();
        filter.ensure_valid()?;
        if wire.ordered_ignores != filter.is_ordered_ignore_required() {
            return Err(
                "ordered mount ignore rules require a matching guest helper and configuration"
                    .into(),
            );
        }
        Ok(config)
    }
}
