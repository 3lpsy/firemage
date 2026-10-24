use serde::Deserialize;
use std::{io, time::Duration};

pub struct Request {
    pub id: String,
    pub command: Command,
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Sync {
        #[serde(default)]
        attachment: usize,
        #[serde(default = "timeout")]
        timeout_ms: u64,
        cancel_after_ms: Option<u64>,
        yield_after_ms: Option<u64>,
        revoke_after_ms: Option<u64>,
    },
    Start {
        #[serde(default)]
        attachment: usize,
        #[serde(default = "timeout")]
        timeout_ms: u64,
    },
    BackgroundStart {
        #[serde(default)]
        attachment: usize,
    },
    Poll {
        operation_id: String,
    },
    Cancel {
        operation_id: String,
    },
    Acknowledge {
        operation_id: String,
    },
    Status,
    Reopen,
    Reconnect {
        #[serde(default)]
        attachment: usize,
    },
    DisconnectSource,
    RevokeSource,
    RestoreSource,
    Attach {
        attachment: usize,
    },
    Detach {
        attachment: usize,
    },
    Shutdown,
}
fn timeout() -> u64 {
    300_000
}
pub fn duration(ms: u64) -> io::Result<Duration> {
    if !(1..=3_600_000).contains(&ms) {
        return Err(io::Error::other("benchmark timeout must be 1..3600000 ms"));
    }
    Ok(Duration::from_millis(ms))
}
impl Request {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let mut object = serde_json::from_slice::<crate::json::Object>(bytes)
            .map_err(io::Error::other)?
            .0;
        let id = object
            .remove("id")
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or_else(|| io::Error::other("missing request ID"))?;
        // Serde's internally tagged unit variants otherwise discard additional fields.
        if matches!(
            object.get("command").and_then(|value| value.as_str()),
            Some(
                "status"
                    | "reopen"
                    | "disconnect_source"
                    | "revoke_source"
                    | "restore_source"
                    | "shutdown"
            )
        ) && object.len() != 1
        {
            return Err(io::Error::other("unexpected benchmark command fields"));
        }
        let command =
            serde_json::from_value(serde_json::Value::Object(object)).map_err(io::Error::other)?;
        let request = Self { id, command };
        if request.id.is_empty()
            || request.id.len() > 64
            || !request
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(io::Error::other("invalid benchmark request ID"));
        }
        Ok(request)
    }
}
