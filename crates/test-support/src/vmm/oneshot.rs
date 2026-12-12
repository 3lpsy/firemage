use super::http::{self, Reply};
use crate::process::{is_flag, option};
use serde_json::{Value, json};
use std::{os::unix::net::UnixListener, process::ExitCode};

/// A guest that powers off as soon as it starts, or whose start fails with `--reject-start`.
pub fn oneshot(args: &[String]) -> anyhow::Result<ExitCode> {
    let is_rejecting = is_flag(args, "--reject-start");
    let listener = UnixListener::bind(option(args, "--api-sock")?)?;
    http::serve(listener, |request| {
        let is_starting = request.method == "PUT"
            && request.path == "/actions"
            && request.json()?["action_type"] == "InstanceStart";
        if is_starting && is_rejecting {
            return Ok(Reply {
                status: "400 Bad Request",
                body: json!({"fault_message": "fixture rejected start"}),
                is_final: false,
            });
        }
        let body = match request.path.as_str() {
            "/" => json!({"state": "Not started"}),
            "/vm/config" => json!({
                "boot-source": {"kernel_image_path": "/kernel"},
                "drives": [{"is_root_device": true}]
            }),
            _ => Value::Null,
        };
        Ok(Reply {
            is_final: is_starting,
            ..Reply::ok(body)
        })
    })
}
