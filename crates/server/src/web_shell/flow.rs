use super::guest_io::INPUT_QUEUE;
use firemage_guest_protocol::{ClientMessage, MAX_DATA_BYTES, ServerMessage};
use serde::Deserialize;

pub(super) const PROTOCOL: &str = "firemage-shell-v2";
const OUTPUT_WINDOW: usize = 65_536;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
enum Control {
    OutputAck { bytes: usize },
}

/// Browser rendering and guest input have separate credit windows. Legacy clients keep TCP
/// backpressure; credited clients always leave the reader available for output acknowledgments.
pub(super) struct Flow {
    enabled: bool,
    output: usize,
    input: usize,
}

impl Flow {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            output: 0,
            input: 0,
        }
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn greeting(&self) -> Option<serde_json::Value> {
        self.enabled.then(|| {
            serde_json::json!({
                "type": "flow-control", "input_frames": INPUT_QUEUE, "output_bytes": OUTPUT_WINDOW
            })
        })
    }

    pub(super) fn is_output_ready(&self) -> bool {
        !self.enabled || self.output <= OUTPUT_WINDOW - MAX_DATA_BYTES
    }

    /// Output is charged in decoded bytes, matching xterm's completion callback.
    pub(super) fn output(&mut self, frame: &ServerMessage) -> anyhow::Result<()> {
        if let ServerMessage::Output { data } = frame {
            let bytes = firemage_guest_protocol::decode_data(data)?.len();
            if self.enabled {
                anyhow::ensure!(
                    bytes <= OUTPUT_WINDOW - self.output,
                    "shell output window exceeded"
                );
                self.output += bytes;
            }
        }
        Ok(())
    }

    /// Control frames terminate here and never reach an older guest helper.
    pub(super) fn receive(&mut self, text: &str) -> anyhow::Result<Option<ClientMessage>> {
        if self.enabled
            && let Ok(Control::OutputAck { bytes }) = serde_json::from_str(text)
        {
            anyhow::ensure!(
                bytes > 0 && bytes <= self.output,
                "invalid shell output acknowledgment"
            );
            self.output -= bytes;
            return Ok(None);
        }
        let message = serde_json::from_str(text)?;
        if self.enabled {
            anyhow::ensure!(self.input < INPUT_QUEUE, "shell input window exceeded");
            self.input += 1;
        }
        Ok(Some(message))
    }

    /// Credit returns only after the guest socket accepts the entire frame.
    pub(super) fn completed(&mut self) -> serde_json::Value {
        self.input -= 1;
        serde_json::json!({"type": "input-ack", "frames": 1})
    }
}
