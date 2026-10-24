use crate::Runtime;
use anyhow::Context;
use firemage_guest_control_protocol::{Command, Request, VERSION};
use firemage_wire::VmSpec;
use std::time::Duration;

pub(super) enum Route {
    Supervisor(Box<VmSpec>),
    Keyboard,
}

pub(super) enum Failure {
    Rejected(String),
    Unconfirmed(anyhow::Error),
}

impl Route {
    pub(super) async fn select(runtime: &Runtime, row: &firemage_orm::vms::Model) -> Self {
        if runtime.is_managed_control_boot(row) {
            let probe = async {
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                let response = runtime
                    .guest_control_response(row, &spec, &request(Command::ShutdownCapabilities))
                    .await?;
                anyhow::Ok(
                    response
                        .shutdown
                        .filter(|cap| cap.managed_supervisor)
                        .map(|_| spec),
                )
            };
            match tokio::time::timeout(Duration::from_secs(2), probe).await {
                Ok(Ok(Some(spec))) => return Self::Supervisor(Box::new(spec)),
                Ok(Ok(None)) => {
                    tracing::info!(vm=%row.id, "managed shutdown supervisor unavailable; using guest power-key handler");
                }
                Ok(Err(error)) => {
                    tracing::debug!(vm=%row.id, error=%format_args!("{error:#}"),
                        "shutdown capability probe unavailable; using guest power-key handler");
                }
                Err(_) => {
                    tracing::debug!(vm=%row.id, "shutdown capability probe timed out; using guest power-key handler");
                }
            }
        }
        Self::Keyboard
    }

    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Supervisor(_) => "managed-supervisor",
            Self::Keyboard => "ctrl-alt-del",
        }
    }

    pub(super) async fn deliver(
        &self,
        runtime: &Runtime,
        row: &firemage_orm::vms::Model,
        fc: &firemage_firecracker::Firecracker,
    ) -> Result<(), Failure> {
        match self {
            Self::Supervisor(spec) => {
                // Once sent, a lost reply may mean the guest already exited. Never try another route.
                tokio::time::timeout(
                    Duration::from_secs(2),
                    runtime.guest_control_response(row, spec, &request(Command::Shutdown)),
                )
                .await
                .context("managed shutdown acknowledgement timed out")
                .and_then(|result| result)
                .map(|_| ())
                .map_err(|error| {
                    if let Some(rejection) = error
                        .downcast_ref::<crate::guest_control::InvalidControlReply>()
                        .and_then(|reply| reply.rejection())
                    {
                        Failure::Rejected(format!("Guest shutdown rejected: {rejection}"))
                    } else {
                        Failure::Unconfirmed(error)
                    }
                })
            }
            Self::Keyboard => {
                let body = serde_json::json!({"action_type":"SendCtrlAltDel"});
                let (status, response) = fc
                    .request("PUT", "/actions", Some(&body))
                    .await
                    .map_err(Failure::Unconfirmed)?;
                if (200..300).contains(&status) {
                    Ok(())
                } else {
                    Err(Failure::Rejected(format!(
                        "Firecracker HTTP {status}: {response}"
                    )))
                }
            }
        }
    }
}

fn request(command: Command) -> Request {
    Request {
        version: VERSION,
        request_id: uuid::Uuid::new_v4().to_string(),
        expected_generation: 0,
        generation: 0,
        command,
    }
}
