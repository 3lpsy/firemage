use firemage_wire::{NetworkAttachment, NetworkSpec};

pub async fn ensure_host_targets(spec: &NetworkSpec) -> anyhow::Result<()> {
    let targets = spec.policy.host_addresses();
    if targets.is_empty() {
        return Ok(());
    }
    let host = crate::host_addresses(None)
        .map_err(|error| error.context(crate::HostUnavailable::Inspection))?;
    if !targets
        .iter()
        .all(|address| host.contains(address) || spec.gateways().contains(address))
    {
        return Err(crate::HostUnavailable::Target.into());
    }
    Ok(())
}

pub(crate) async fn configure(
    mutation: &crate::routing::Mutation,
    tag: &crate::routing::Tag,
    index: u32,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
) -> anyhow::Result<()> {
    let (tap, _) = crate::identifiers(&tag.id.to_string())?;
    let tap = tap.as_str();
    let snapshot = crate::routing::Snapshot::gather(mutation).await?;
    crate::routing::ownership::ensure_link(
        &snapshot,
        &tag.context,
        &tag.id.to_string(),
        Some(index),
        true,
    )?;
    let identity = spec.identity(attachment)?;
    crate::ensure_host_identity(&identity, Some(tap))?;
    ensure_host_targets(spec).await?;
    if attachment.address6.is_some() {
        for (name, value) in [
            ("accept_ra", "0"),
            ("autoconf", "0"),
            ("accept_redirects", "0"),
            ("use_tempaddr", "0"),
            ("accept_dad", "0"),
        ] {
            mutation.ensure_current()?;
            let fresh = crate::routing::Snapshot::gather(mutation).await?;
            crate::routing::ownership::ensure_link(
                &fresh,
                &tag.context,
                &tag.id.to_string(),
                Some(index),
                true,
            )?;
            tokio::fs::write(format!("/proc/sys/net/ipv6/conf/{tap}/{name}"), value)
                .await
                .map_err(|error| {
                    anyhow::anyhow!(
                        "IPv6 TAP configuration requires enabled IPv6 support ({name}): {error}"
                    )
                })?;
        }
        let disabled =
            tokio::fs::read_to_string(format!("/proc/sys/net/ipv6/conf/{tap}/disable_ipv6"))
                .await?;
        anyhow::ensure!(
            disabled.trim() == "0",
            "IPv6 is disabled on the managed TAP"
        );
    }
    for pair in identity.pairs() {
        let family = if pair.is_ipv6() { "-6" } else { "-4" };
        let prefix = if pair.is_ipv6() { 128 } else { 32 };
        let address = format!("{}/{prefix}", pair.gateway());
        let mut args = vec![family, "address", "replace", &address, "dev", tap];
        if pair.is_ipv6() {
            args.push("nodad");
        }
        mutation.ip(&args).await?;
    }
    // Callers install filters before configuration; Linux requires an up link for nexthop routes.
    mutation.ip(&["link", "set", tap, "up"]).await?;
    ensure_guest_neighbors(mutation, tag, index, spec, attachment).await?;
    crate::routing::routes::ensure_routes(mutation, tag, tap, false).await?;
    Ok(())
}

// The managed NIC already fixes its MAC; resolve only that exact guest on the proved owned TAP.
pub(crate) async fn ensure_guest_neighbors(
    mutation: &crate::routing::Mutation,
    tag: &crate::routing::Tag,
    index: u32,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
) -> anyhow::Result<()> {
    let identity = spec.identity(attachment)?;
    let mac = attachment.mac()?;
    anyhow::ensure!(
        tag.identity == identity,
        "neighbor identity differs from the owned TAP"
    );
    anyhow::ensure!(
        tag.phase != crate::routing::Phase::Removing,
        "removing TAP cannot admit neighbors"
    );
    let (tap, _) = crate::identifiers(&tag.id.to_string())?;
    for pair in identity.pairs() {
        let fresh = crate::routing::Snapshot::gather(mutation).await?;
        let link = crate::routing::ownership::ensure_link(
            &fresh,
            &tag.context,
            &tag.id.to_string(),
            Some(index),
            true,
        )?;
        anyhow::ensure!(
            link.tag.as_ref() == Some(tag),
            "TAP ownership changed before neighbor update"
        );
        let family = if pair.is_ipv6() { "-6" } else { "-4" };
        mutation
            .ip(&[
                family,
                "neigh",
                "replace",
                &pair.guest().to_string(),
                "lladdr",
                mac,
                "nud",
                "permanent",
                "dev",
                &tap,
            ])
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
