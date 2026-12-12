use super::{
    Mutation, Phase, Snapshot, Tag, fingerprints, legacy_routes::LegacyRoute, legacy_syntax,
    ownership,
};
use anyhow::{Context, ensure};

pub(crate) struct LegacyProof {
    pub tag: Tag,
    pub index: u32,
    pub routes: Vec<LegacyRoute>,
    pub rules: String,
    pub tables: Vec<(&'static str, String)>,
}

// Runtime verifies the VMM socket peer/start and NIC before requesting this host proof.
pub(crate) async fn prove(
    mutation: &Mutation,
    update: &crate::RulesReplacement,
    gateway_mac: &str,
) -> anyhow::Result<LegacyProof> {
    let snapshot = Snapshot::gather(mutation).await?;
    let (tap, table) = crate::identifiers(&update.id)?;
    let link = snapshot.link(&tap).context("legacy TAP is missing")?;
    ensure!(
        link.raw["linkinfo"]["info_kind"] == "tun"
            && link.raw["linkinfo"]["info_data"]["type"] == "tap",
        "legacy TAP type differs from the recorded NIC topology"
    );
    ensure!(
        link.raw["address"]
            .as_str()
            .is_some_and(|mac| mac.eq_ignore_ascii_case(gateway_mac)),
        "legacy TAP gateway MAC cannot be proved from this VM identity; an old restored VM may retain another VM's gateway MAC: stop the VM normally before upgrading; the TAP and data are retained"
    );
    let mut tag = Tag::new(
        &update.id,
        &update.routing,
        update.network.identity(&update.attachment)?,
    )?;
    tag.phase = Phase::Adopting;
    if let Some(previous) = &link.tag {
        ensure!(
            previous.is_owner(&update.routing, &update.id)
                && previous.context == update.routing
                && previous.identity == tag.identity
                && previous.phase == Phase::Adopting,
            "legacy adoption cannot claim an existing ownership tag"
        );
    } else {
        ensure!(
            link.raw["ifalias"].as_str().unwrap_or_default().is_empty(),
            "legacy TAP has a foreign alias"
        );
    }
    for pair in tag.identity.pairs() {
        ensure!(
            !snapshot.links.iter().any(|other| other.index != link.index
                && other.tag.as_ref().is_some_and(|other| other
                    .identity
                    .pairs()
                    .iter()
                    .any(|other| other.guest() == pair.guest()))),
            "legacy guest address conflicts with another installation"
        );
        let assigned = snapshot
            .addresses
            .iter()
            .find(|row| row["ifindex"].as_u64() == Some(link.index as u64))
            .context("legacy TAP addresses are missing")?;
        ensure!(
            assigned["addr_info"]
                .as_array()
                .is_some_and(|addresses| addresses
                    .iter()
                    .any(|address| address["local"] == pair.gateway().to_string()
                        && address["prefixlen"] == if pair.is_ipv6() { 128 } else { 32 })),
            "legacy gateway address/prefix differs"
        );
        for row in &snapshot.addresses {
            ensure!(
                !row["addr_info"]
                    .as_array()
                    .is_some_and(|addresses| addresses
                        .iter()
                        .any(|address| address["local"] == pair.guest().to_string())),
                "legacy guest address is assigned on the host"
            );
        }
    }
    let assigned = snapshot
        .addresses
        .iter()
        .find(|row| row["ifindex"].as_u64() == Some(link.index as u64))
        .context("legacy addresses are missing")?;
    for address in assigned["addr_info"]
        .as_array()
        .context("legacy addresses are invalid")?
    {
        let local: std::net::IpAddr = address["local"]
            .as_str()
            .context("legacy address missing local value")?
            .parse()?;
        let gateway = tag.identity.pairs().iter().any(|pair| {
            pair.gateway() == local && address["prefixlen"] == if pair.is_ipv6() { 128 } else { 32 }
        });
        let link_local = fingerprints::mac_link_local(gateway_mac).is_some_and(|expected| {
            local == std::net::IpAddr::V6(expected) && address["prefixlen"] == 64
        });
        ensure!(
            gateway || link_local,
            "legacy TAP contains an unexpected assigned address"
        );
    }
    let mut routes = Vec::new();
    for pair in tag.identity.pairs() {
        let candidates = snapshot.routes[usize::from(pair.is_ipv6())]
            .iter()
            .filter(|raw| {
                fingerprints::exact_destination(raw) == Some(pair.guest())
                    && fingerprints::table(raw).ok() != Some(update.routing.table)
            })
            .collect::<Vec<_>>();
        ensure!(
            candidates.len() <= 1,
            "legacy guest has multiple exact host routes"
        );
        if let Some(raw) = candidates.first() {
            routes.push(LegacyRoute::prove(raw, *pair, &tap)?);
        } else {
            ensure!(link.tag.is_some(), "untagged legacy guest route is missing");
        }
    }
    let allowed_tables = ownership::table_names(&update.id)?;
    for object in &snapshot.nft_objects {
        for (kind, value) in object.as_object().into_iter().flatten() {
            if kind == "metainfo" || kind == "table" {
                continue;
            }
            if is_string_present(value, &tap) {
                ensure!(allowed_tables.iter().any(|(family, name)| value["family"] == *family && value["table"] == *name),
                    "unknown firewall object references legacy TAP {tap}");
            }
        }
    }
    for (family, entries) in snapshot.routes.iter().enumerate() {
        for raw in entries
            .iter()
            .filter(|raw| fingerprints::is_referencing_device(raw, &tap))
        {
            let legacy = tag
                .identity
                .pairs()
                .iter()
                .filter(|pair| pair.is_ipv6() == (family == 1))
                .any(|pair| LegacyRoute::prove(raw, *pair, &tap).is_ok());
            let owned = fingerprints::Route::owned(raw, family == 1)
                .is_ok_and(|route| ownership::is_expected_route(&route, &tag, &tap));
            let gateway = tag
                .identity
                .pairs()
                .iter()
                .any(|pair| fingerprints::is_kernel_gateway_route(raw, pair.gateway(), &tap));
            let link_local =
                family == 1 && fingerprints::is_kernel_ipv6_link_route(raw, gateway_mac, &tap);
            ensure!(
                legacy || owned || gateway || link_local,
                "foreign route references legacy TAP {tap}: {raw}"
            );
        }
    }
    if let Some(pending) = snapshot.table("netdev", &format!("{table}pending")) {
        ensure!(
            pending.get("comment").is_none() || (pending["comment"] == tag.table_comment()),
            "foreign legacy traffic gate"
        );
        let text = String::from_utf8(
            mutation
                .output(
                    "nft",
                    &[
                        "--stateless",
                        "--numeric",
                        "--numeric-priority",
                        "list",
                        "table",
                        "netdev",
                        &format!("{table}pending"),
                    ],
                    None,
                )
                .await?,
        )?;
        let text = text.replace(&format!("comment \"{}\"", tag.table_comment()), "");
        legacy_syntax::ensure_matches(
            &format!(
                "table netdev {table}pending {{ chain ingress {{ type filter hook ingress device \"{tap}\" priority -501; policy drop; }} }}"
            ),
            &text,
        )
        .context("legacy pending traffic gate proof")?;
    }
    ownership::ensure_shared(&snapshot, &update.routing)?;
    let (expected, tables) =
        super::legacy_firewall::prove(mutation, update, &snapshot, &tag, link.tag.is_some())
            .await?;
    Ok(LegacyProof {
        tag,
        index: link.index,
        routes,
        rules: expected,
        tables,
    })
}

pub(super) fn is_string_present(value: &serde_json::Value, expected: &str) -> bool {
    match value {
        serde_json::Value::String(value) => value == expected,
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| is_string_present(value, expected)),
        serde_json::Value::Object(values) => values
            .values()
            .any(|value| is_string_present(value, expected)),
        _ => false,
    }
}
