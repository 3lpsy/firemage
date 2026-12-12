use super::{Mutation, Phase, Snapshot, ownership, routes};
use anyhow::{Context, ensure};

#[derive(Clone, Copy)]
pub enum RecoveryAdmission {
    Active,
    PendingRepair,
}

/// Pending repair proves a closed owned gate; only a later explicit resume may reopen it.
pub async fn recover(
    update: &crate::RulesReplacement,
    gateway_mac: &str,
    admission: RecoveryAdmission,
) -> anyhow::Result<()> {
    let (update, gateway_mac) = (update.clone(), gateway_mac.to_owned());
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = Mutation::acquire().await?;
        recover_locked(&mut mutation, &update, &gateway_mac, admission).await
    })
    .await?
}

pub(crate) async fn recover_locked(
    mutation: &mut Mutation,
    update: &crate::RulesReplacement,
    gateway_mac: &str,
    admission: RecoveryAdmission,
) -> anyhow::Result<()> {
    // Nothing has changed yet, so a failed read leaves the last proven network in place.
    let snapshot = Snapshot::gather(mutation)
        .await
        .map_err(|error| error.context(crate::HostUnavailable::Inspection))?;
    let (tap, _) = crate::identifiers(&update.id)?;
    let link = snapshot.link(&tap).context("managed TAP is missing")?;
    if link.tag.is_none()
        || link
            .tag
            .as_ref()
            .is_some_and(|tag| tag.phase == Phase::Adopting)
    {
        return super::legacy::adopt(mutation, update, gateway_mac, admission).await;
    }
    let (context, id, network, attachment) = (
        update.routing.clone(),
        update.id.clone(),
        update.network.clone(),
        update.attachment.clone(),
    );
    let link = ownership::ensure_link(&snapshot, &context, &id, None, true)?;
    let tag = link.tag.clone().context("missing routing tag")?;
    let index = link.index;
    ensure!(
        tag.identity == network.identity(&attachment)?,
        "recovered guest identity differs from routing ownership"
    );
    if matches!(admission, RecoveryAdmission::PendingRepair) && tag.phase != Phase::Removing {
        ownership::ensure_shared(&snapshot, &context)?;
        return super::suspend_locked(mutation, &context, &id).await;
    }
    if matches!(tag.phase, Phase::Fencing | Phase::Fenced | Phase::Removing) {
        ownership::ensure_shared(&snapshot, &context)?;
        super::gate_locked(mutation, &context, &id).await?;
        super::ensure_down_locked(mutation, &tag, index).await?;
        anyhow::bail!(
            "owned TAP {} is {:?}; explicit Refresh repair, Resume or Stop is required",
            link.name,
            tag.phase
        );
    }
    ownership::ensure_shared(&snapshot, &context)?;
    let needs_repair = tag.identity.pairs().iter().any(|pair| {
        let family = usize::from(pair.is_ipv6());
        !snapshot.routes[family].iter().any(|raw| {
            super::fingerprints::Route::owned(raw, pair.is_ipv6()).is_ok_and(|route| {
                ownership::expected_route(&tag, &link.name, pair.is_ipv6(), false).as_ref()
                    == Some(&route)
            })
        }) || !snapshot.rules[family]
            .iter()
            .any(|rule| super::fingerprints::is_owned_rule(rule, context.table, context.priority))
    });
    let result = async {
        crate::services::ensure_context(update)?;
        if needs_repair {
            super::gate_locked(mutation, &context, &id).await?;
            ownership::ensure_policy_tables(&Snapshot::gather(mutation).await?, &id)?;
            crate::topology::configure(mutation, &tag, index, &network, &attachment).await?;
        }
        routes::verify(
            mutation,
            &tag,
            &link.name,
            &network.policy.host_addresses(),
            &crate::services::marks(&id)?,
        )
        .await?;
        if !needs_repair {
            crate::topology::ensure_guest_neighbors(mutation, &tag, index, &network, &attachment)
                .await?;
        }
        if needs_repair || tag.phase != Phase::Active {
            super::open_locked(mutation, &tag, index).await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        mutation.begin_rollback();
        if let Err(fence) = super::suspend_locked(mutation, &context, &id).await {
            anyhow::bail!("{error:#}; owned network fencing incomplete: {fence:#}");
        }
        return Err(error);
    }
    crate::services::restore_context(update)?;
    Ok(())
}
