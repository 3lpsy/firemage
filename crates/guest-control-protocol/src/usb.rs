use serde::{Deserialize, Serialize};
use std::{fmt, io};
use uuid::Uuid;

pub const USB_PORT: u32 = 1020;
pub const USB_VERSION: u32 = 1;
pub const MAX_USB_ATTACHMENTS: usize = 16;

#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
/// A handoff credential, deliberately omitted from debug output of enclosing messages.
pub struct UsbToken([u8; 32]);

impl TryFrom<String> for UsbToken {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(io::Error::other("invalid USB attachment token"));
        }
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)
                .map_err(io::Error::other)?;
        }
        Ok(Self(bytes))
    }
}

impl From<UsbToken> for String {
    fn from(token: UsbToken) -> Self {
        token.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

impl fmt::Debug for UsbToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("UsbToken([redacted])")
    }
}

impl UsbToken {
    pub fn is_equal(&self, other: &Self) -> bool {
        self.0
            .iter()
            .zip(&other.0)
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UsbSpeed {
    Low,
    Full,
    High,
    Super,
    SuperPlus,
}

impl UsbSpeed {
    pub fn kernel_value(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Full => 2,
            Self::High => 3,
            Self::Super => 5,
            Self::SuperPlus => 6,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbPrepare {
    pub attachment: Uuid,
    pub generation: u64,
    pub devid: u32,
    pub speed: UsbSpeed,
    pub token: UsbToken,
}

impl UsbPrepare {
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.attachment.is_nil()
            || self.generation == 0
            || self.devid >> 16 == 0
            || !(1..=127).contains(&(self.devid & 0xffff))
        {
            return Err(io::Error::other("invalid USB attachment"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbDataHello {
    pub version: u32,
    pub attachment: Uuid,
    pub generation: u64,
    pub token: UsbToken,
}

impl UsbDataHello {
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.version != USB_VERSION || self.attachment.is_nil() || self.generation == 0 {
            return Err(io::Error::other("invalid USB data handshake"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbDataReady {
    pub version: u32,
}

impl UsbDataReady {
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.version != USB_VERSION {
            return Err(io::Error::other("unsupported USB data handshake version"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UsbAttachmentState {
    Prepared,
    Attached,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbAttachmentStatus {
    pub attachment: Uuid,
    pub generation: u64,
    pub port: u32,
    pub state: UsbAttachmentState,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbStatus {
    pub version: u32,
    pub available: bool,
    pub reason: Option<String>,
    pub max_devices: u32,
    pub attachments: Vec<UsbAttachmentStatus>,
}

impl UsbStatus {
    /// Bounds guest-reported state; successful validation does not establish host authorization.
    pub fn ensure_valid(&self) -> io::Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        let mut ports = std::collections::BTreeSet::new();
        if self.version != USB_VERSION
            || self.max_devices as usize > MAX_USB_ATTACHMENTS
            || (self.available && self.max_devices == 0)
            || self.attachments.len() > self.max_devices as usize
            || self
                .reason
                .as_ref()
                .is_some_and(|reason| !is_valid_diagnostic(reason))
            || self.attachments.iter().any(|attachment| {
                attachment.attachment.is_nil()
                    || attachment.generation == 0
                    || attachment.port >= 4096
                    || !ids.insert(attachment.attachment)
                    || !ports.insert(attachment.port)
                    || attachment
                        .error
                        .as_ref()
                        .is_some_and(|error| !is_valid_diagnostic(error))
            })
        {
            return Err(io::Error::other("invalid guest USB status"));
        }
        Ok(())
    }
}

fn is_valid_diagnostic(message: &str) -> bool {
    message.len() <= 1024 && !message.chars().any(char::is_control)
}
