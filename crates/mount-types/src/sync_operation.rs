use serde::{Deserialize, Serialize};

/// Fences a reconciliation to the host-adopted run and current binding generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncOperation {
    pub run_token: String,
    pub binding_generation: u64,
    pub operation_id: String,
}

impl SyncOperation {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if !is_sync_token(&self.run_token)
            || !is_sync_token(&self.operation_id)
            || self.binding_generation == 0
        {
            return Err("invalid mount synchronization operation".into());
        }
        Ok(())
    }
}

/// Captures flush coverage before either scan; only durable settlement may report it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncTicket {
    pub operation: SyncOperation,
    pub captured_flush_token: Option<String>,
}

impl SyncTicket {
    pub fn ensure_valid(&self) -> Result<(), String> {
        self.operation.ensure_valid()?;
        if self
            .captured_flush_token
            .as_deref()
            .is_some_and(|token| !is_sync_token(token))
        {
            return Err("invalid mount flush token".into());
        }
        Ok(())
    }
}

pub fn is_sync_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                *byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(byte)
            }
        })
        && bytes
            .iter()
            .any(|byte| (b'1'..=b'9').contains(byte) || (b'a'..=b'f').contains(byte))
}

#[cfg(test)]
#[path = "tests/sync_operation_tests.rs"]
mod tests;
