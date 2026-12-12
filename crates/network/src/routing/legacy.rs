use super::{Mutation, RecoveryAdmission, Snapshot, legacy_proof, ownership, routes};
use anyhow::Context;

/// A verified legacy gate remains closed until routes and filters have been migrated.
pub(crate) async fn adopt(
    mutation: &mut Mutation,
    update: &crate::RulesReplacement,
    gateway_mac: &str,
    admission: RecoveryAdmission,
) -> anyhow::Result<()> {
    let proof = legacy_proof::prove(mutation, update, gateway_mac).await?;
    let (tap, table) = crate::identifiers(&update.id)?;
    // Re-read the complete proof immediately before the first host mutation.
    let fresh = legacy_proof::prove(mutation, update, gateway_mac).await?;
    anyhow::ensure!(
        fresh.index == proof.index && fresh.routes == proof.routes && fresh.rules == proof.rules,
        "legacy topology changed before adoption"
    );
    let gate = format!(
        "add table netdev {table}pending {{ comment \"{}\"; }}\nadd chain netdev {table}pending ingress {{ type filter hook ingress device \"{tap}\" priority -501; policy drop; }}\n",
        proof.tag.table_comment()
    );
    let snapshot = Snapshot::gather(mutation).await?;
    let delete_gate = if snapshot
        .table("netdev", &format!("{table}pending"))
        .is_some()
    {
        format!("delete table netdev {table}pending\n")
    } else {
        String::new()
    };
    let result = async {
        crate::services::ensure_context(update)?;
        mutation.nft(&(delete_gate + &gate)).await?;
        mutation
            .ip(&["link", "set", "dev", &tap, "alias", &proof.tag.encode()?])
            .await?;
        let mut script = String::new();
        for (family, name) in &proof.tables {
            script += &format!("delete table {family} {name}\n");
        }
        script += &ownership::tagged_rules(&proof.rules, &proof.tag)?;
        mutation.nft(&script).await?;
        crate::topology::configure(
            mutation,
            &proof.tag,
            proof.index,
            &update.network,
            &update.attachment,
        )
        .await?;
        routes::verify(
            mutation,
            &proof.tag,
            &tap,
            &update.network.policy.host_addresses(),
            &[],
        )
        .await?;
        for route in &proof.routes {
            route.remove(mutation).await?;
        }
        match admission {
            RecoveryAdmission::Active => {
                super::open_locked(mutation, &proof.tag, proof.index).await?
            }
            RecoveryAdmission::PendingRepair => {
                super::suspend_locked(mutation, &update.routing, &update.id).await?;
            }
        }
        if matches!(admission, RecoveryAdmission::Active) {
            crate::services::restore_context(update)?;
        }
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = result {
        mutation.begin_rollback();
        let snapshot = Snapshot::gather(mutation).await?;
        let link = snapshot
            .link(&tap)
            .context("legacy TAP disappeared during migration")?;
        if link.index == proof.index
            && link
                .tag
                .as_ref()
                .is_some_and(|tag| tag.is_owner(&update.routing, &update.id))
            && let Err(fence) = super::suspend_locked(mutation, &update.routing, &update.id).await
        {
            anyhow::bail!("{error:#}; legacy network remains gated; fencing incomplete: {fence:#}");
        }
        // An untagged rollback retains its closed gate; DOWN could erase unproved new routes.
        return Err(error);
    }
    Ok(())
}
