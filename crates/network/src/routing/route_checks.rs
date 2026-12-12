use super::{
    Mutation, Snapshot, Tag,
    fingerprints::{self, Route},
    ownership,
};
use anyhow::{Context, ensure};

pub(crate) async fn verify(
    mutation: &Mutation,
    tag: &Tag,
    tap: &str,
    sources: &[std::net::IpAddr],
    marks: &[u32],
) -> anyhow::Result<()> {
    for pair in tag.identity.pairs() {
        let family = if pair.is_ipv6() { "-6" } else { "-4" };
        let destination = pair.guest().to_string();
        let gateway = pair.gateway().to_string();
        let mut lookups = vec![
            vec![
                family.to_owned(),
                "-j".into(),
                "-N".into(),
                "route".into(),
                "get".into(),
                destination.clone(),
            ],
            vec![
                family.into(),
                "-j".into(),
                "-N".into(),
                "route".into(),
                "get".into(),
                destination.clone(),
                "from".into(),
                gateway.clone(),
            ],
            vec![
                family.into(),
                "-j".into(),
                "-N".into(),
                "route".into(),
                "get".into(),
                destination.clone(),
                "from".into(),
                gateway.clone(),
                "fibmatch".into(),
            ],
        ];
        for source in sources
            .iter()
            .filter(|source| source.is_ipv6() == pair.is_ipv6())
        {
            lookups.push(vec![
                family.into(),
                "-j".into(),
                "-N".into(),
                "route".into(),
                "get".into(),
                destination.clone(),
                "from".into(),
                source.to_string(),
            ]);
        }
        for mark in marks {
            lookups.push(vec![
                family.into(),
                "-j".into(),
                "-N".into(),
                "route".into(),
                "get".into(),
                destination.clone(),
                "from".into(),
                gateway.clone(),
                "mark".into(),
                mark.to_string(),
            ]);
        }
        for args in lookups {
            let result = mutation.json("ip", &args.iter().map(String::as_str).collect::<Vec<_>>()).await
                .with_context(|| format!("routing lookup for {} failed with table {} priority {}; inspect earlier policy rules", pair.guest(), tag.context.table, tag.context.priority))?;
            let rows = result.as_array().context("route lookup is not an array")?;
            ensure!(
                rows.len() == 1,
                "ambiguous route lookup for {}",
                pair.guest()
            );
            let row = &rows[0];
            ensure!(
                row["dev"].as_str() == Some(tap)
                    && fingerprints::table(row)? == tag.context.table
                    && fingerprints::kind(row) == Some(1)
                    && row.get("gateway").is_none()
                    && row.get("nexthops").is_none(),
                "routing conflict for {}: selected interface {} table {}; expected {tap} table {} at priority {}; inspect competing rules before priority {} and choose an explicit network_rule_priority",
                pair.guest(),
                row["dev"].as_str().unwrap_or("none"),
                fingerprints::table(row)?,
                tag.context.table,
                tag.context.priority,
                tag.context.priority
            );
        }
    }
    Ok(())
}

pub(crate) fn ensure_no_foreign_references(
    snapshot: &Snapshot,
    tag: &Tag,
    tap: &str,
) -> anyhow::Result<()> {
    let mac = snapshot
        .link(tap)
        .and_then(|link| link.raw["address"].as_str());
    for (family, rows) in snapshot.routes.iter().enumerate() {
        for row in rows
            .iter()
            .filter(|row| fingerprints::is_referencing_device(row, tap))
        {
            let owned = Route::owned(row, family == 1)
                .is_ok_and(|route| ownership::is_expected_route(&route, tag, tap));
            let kernel = tag
                .identity
                .pairs()
                .iter()
                .filter(|pair| pair.is_ipv6() == (family == 1))
                .any(|pair| fingerprints::is_kernel_gateway_route(row, pair.gateway(), tap));
            let link_kernel = family == 1
                && mac.is_some_and(|mac| fingerprints::is_kernel_ipv6_link_route(row, mac, tap));
            ensure!(
                owned || kernel || link_kernel,
                "foreign route references owned TAP {tap}; retain its drop gate and link state because DOWN would erase the route; remove that route explicitly before retrying repair or Stop: {row}"
            );
        }
    }
    Ok(())
}
