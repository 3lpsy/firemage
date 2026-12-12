use anyhow::Context;
use firemage_wire::{NetworkAttachment, NetworkSpec};
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Clone)]
pub struct RulesReplacement {
    pub routing: crate::RoutingContext,
    pub id: String,
    pub network: NetworkSpec,
    pub attachment: NetworkAttachment,
    pub ports: Vec<u16>,
    /// Keeps monitoring enabled; cumulative counters are banked before replacing rules.
    pub monitor: Option<crate::MonitorRules>,
}

/// Replace all affected filters in one nft transaction without changing TAP identity.
pub async fn replace_rules(updates: &[RulesReplacement]) -> anyhow::Result<()> {
    let updates = updates.to_vec();
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mutation = crate::routing::Mutation::acquire().await?;
        replace_rules_locked(&updates, &mutation).await
    })
    .await?
}

pub(crate) async fn replace_rules_locked(
    updates: &[RulesReplacement],
    mutation: &crate::routing::Mutation,
) -> anyhow::Result<()> {
    if updates.is_empty() {
        return Ok(());
    }
    let mut rules = String::new();
    let mut readings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for update in updates {
        crate::services::ensure_context(update)?;
        let snapshot = crate::routing::Snapshot::gather(mutation).await?;
        let link = crate::routing::ownership::ensure_link(
            &snapshot,
            &update.routing,
            &update.id,
            None,
            true,
        )?;
        let tag = link.tag.as_ref().context("missing routing ownership")?;
        crate::routing::ownership::ensure_shared(&snapshot, &update.routing)?;
        anyhow::ensure!(
            tag.identity == update.network.identity(&update.attachment)?,
            "filter update changes owned guest identity"
        );
        if crate::services::is_monitored(&update.id)? {
            readings.push((
                update.id.clone(),
                crate::counters::raw_counters(&update.id).await?,
            ));
        }
        let (tap, table) = crate::identifiers(&update.id)?;
        anyhow::ensure!(seen.insert(table.clone()), "duplicate VM firewall update");
        let next = crate::rules_monitored(
            &tap,
            &table,
            &update.network,
            &update.attachment,
            &update.ports,
            update.monitor,
        )?;
        let next = crate::routing::ownership::tagged_rules(
            &crate::services::render(&update.id, next)?,
            tag,
        )?;
        rules.push_str(&crate::routing::ownership::tagged_rules(
            &crate::services::replacement_guard_rules(
                &update.id,
                &crate::services::guard(update)?,
            )?,
            tag,
        )?);
        rules.push_str(&format!("delete table netdev {table}\n{next}"));
    }
    mutation.nft(&rules).await?;
    for (id, reading) in readings {
        crate::services::bank_counters(&id, reading)?;
    }
    for update in updates {
        crate::services::remember(update)?;
    }
    Ok(())
}

pub(crate) async fn nft_check(rules: &str) -> anyhow::Result<()> {
    run_nft(rules, true).await
}
async fn run_nft(rules: &str, check: bool) -> anyhow::Result<()> {
    let mut command = Command::new("nft");
    if check {
        command.arg("--check");
    }
    let mut child = command
        .args(["-f", "-"])
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .context("nft stdin")?
        .write_all(rules.as_bytes())
        .await?;
    let output = child.wait_with_output().await?;
    anyhow::ensure!(
        output.status.success(),
        "nft policy update failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

/// Block new guest traffic while keeping the proved owned TAP up for FIN/RST.
pub async fn quiesce(context: &crate::RoutingContext, id: &str) -> anyhow::Result<()> {
    let (context, id) = (context.clone(), id.to_owned());
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mutation = crate::routing::Mutation::acquire().await?;
        crate::routing::gate_locked(&mutation, &context, &id)
            .await
            .map(|_| ())
    })
    .await?
}

/// Restore owned routes and verify host policy before removing the traffic gate.
pub async fn resume(
    context: &crate::RoutingContext,
    id: &str,
    network: &NetworkSpec,
    attachment: &NetworkAttachment,
) -> anyhow::Result<()> {
    let (context, id, network, attachment) = (
        context.clone(),
        id.to_owned(),
        network.clone(),
        attachment.clone(),
    );
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = crate::routing::Mutation::acquire().await?;
        let (tag, index) = crate::routing::gate_locked(&mutation, &context, &id).await?;
        anyhow::ensure!(
            tag.context == context && tag.identity == network.identity(&attachment)?,
            "resume routing identity differs from the owned TAP"
        );
        anyhow::ensure!(
            tag.phase != crate::routing::Phase::Removing,
            "owned network removal must complete before resume"
        );
        let tag = crate::routing::set_phase(&mutation, &tag, index, crate::routing::Phase::Fencing)
            .await?;
        let result = async {
            crate::topology::configure(&mutation, &tag, index, &network, &attachment).await?;
            let (tap, _) = crate::identifiers(&id)?;
            crate::routing::routes::verify(
                &mutation,
                &tag,
                &tap,
                &network.policy.host_addresses(),
                &crate::services::marks(&id)?,
            )
            .await?;
            crate::routing::open_locked(&mutation, &tag, index).await
        }
        .await;
        if let Err(error) = result {
            mutation.begin_rollback();
            if let Err(rollback) = crate::routing::suspend_locked(&mutation, &context, &id).await {
                anyhow::bail!(
                    "{error:#}; disabling incomplete network resume failed: {rollback:#}"
                );
            }
            return Err(error);
        }
        Ok(())
    })
    .await?
}
