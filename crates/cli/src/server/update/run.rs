use crate::args::HostUpdate;
use firemage_client::{Client, HostUpdateInstallError};
use firemage_wire::HostUpdateStatus;
use serde_json::{Value, json};
use std::time::Duration;

pub async fn run(command: HostUpdate, client: &Client) -> anyhow::Result<Value> {
    match command {
        HostUpdate::Status => Ok(serde_json::to_value(client.host_update_status().await?)?),
        HostUpdate::Check { version } => Ok(serde_json::to_value(
            client.host_update_check(&version).await?,
        )?),
        HostUpdate::Install { version } => install(client, &version).await,
    }
}

async fn install(client: &Client, version: &str) -> anyhow::Result<Value> {
    firemage_wire::ensure_release_version(version)?;
    let before = client.host_update_status().await?;
    if before.current_version == version {
        client.ensure_host_health().await?;
        return Ok(json!({"changed":false,"status":"current","version":version}));
    }
    let checked = client.host_update_check(version).await?;
    ensure_selection(&checked, version)?;
    let release_id = checked
        .release_id
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("checked release has no identity"))?;
    let uncertain = match client.host_update_install(release_id).await {
        Ok(accepted) => {
            anyhow::ensure!(
                accepted.version == version && accepted.status == "restarting",
                "install acknowledgement differs; inspect update status before retrying"
            );
            false
        }
        Err(HostUpdateInstallError::UnknownOutcome) => true,
        Err(error) => return Err(error.into()),
    };
    wait_for_version(
        client,
        version,
        Duration::from_secs(120),
        Duration::from_secs(1),
    )
    .await?;
    Ok(
        json!({"changed":true,"status":"healthy","version":version,"recovered_unknown_outcome":uncertain}),
    )
}

pub(super) fn ensure_selection(status: &HostUpdateStatus, version: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        status.available,
        "requested signed release is not available"
    );
    // Older servers check latest even when given a target; that must never install a different version.
    anyhow::ensure!(
        status.version.as_deref() == Some(version),
        "checked release differs from requested version; no install was sent"
    );
    anyhow::ensure!(
        status.blocked.is_empty(),
        "host update is blocked: {}",
        status.blocked.join("; ")
    );
    Ok(())
}

pub(super) async fn wait_for_version(
    client: &Client,
    version: &str,
    limit: Duration,
    interval: Duration,
) -> anyhow::Result<()> {
    let waiting = async {
        loop {
            if let Ok(status) = client.host_update_status().await {
                ensure_journal(&status, version)?;
                if status.current_version == version && client.ensure_host_health().await.is_ok() {
                    return Ok(());
                }
            }
            tokio::time::sleep(interval).await;
        }
    };
    tokio::time::timeout(limit, waiting).await.map_err(|_| {
        anyhow::anyhow!(
            "installed version and health were not confirmed; inspect update status before retrying"
        )
    })?
}

fn ensure_journal(status: &HostUpdateStatus, version: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !status
            .last_update
            .as_ref()
            .is_some_and(|journal| journal.version == version && journal.phase == "failed"),
        "host update journal reports failure; inspect update status before retrying"
    );
    Ok(())
}
