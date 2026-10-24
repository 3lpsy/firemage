use super::{Mutation, Snapshot, Tag, legacy_syntax, ownership};
use anyhow::{Context, ensure};

pub(super) async fn prove(
    mutation: &Mutation,
    update: &crate::RulesReplacement,
    snapshot: &Snapshot,
    tag: &Tag,
    tagged: bool,
) -> anyhow::Result<(String, Vec<(&'static str, String)>)> {
    let (tap, table) = crate::identifiers(&update.id)?;
    let mut observed_monitor = update.monitor;
    if let Some(monitor) = &mut observed_monitor {
        let groups = snapshot
            .nft_objects
            .iter()
            .filter_map(|object| object.get("rule"))
            .filter(|rule| {
                rule["table"].as_str().is_some_and(|name| {
                    name == table
                        || name == format!("{table}services")
                        || name == format!("{table}icmp")
                })
            })
            .flat_map(|rule| rule["expr"].as_array().into_iter().flatten())
            .filter_map(|expression| expression["log"]["group"].as_u64())
            .collect::<std::collections::BTreeSet<_>>();
        ensure!(
            groups.len() <= 1,
            "legacy monitoring has inconsistent nflog groups"
        );
        monitor.group = groups.first().copied().map(u16::try_from).transpose()?;
    }
    let mut expected = crate::rules_monitored(
        &tap,
        &table,
        &update.network,
        &update.attachment,
        &update.ports,
        observed_monitor,
    )?;
    let mut context = update.clone();
    context.monitor = observed_monitor;
    expected += &crate::udp_guard::rules(&context, &[], &[])?;
    expected += &crate::icmp_guard::rules(&context, &[], &[])?;
    let mut observed = String::new();
    let mut tables = Vec::new();
    for (family, name) in ownership::table_names(&update.id)? {
        if name.ends_with("pending") {
            continue;
        }
        let table = snapshot
            .table(family, &name)
            .with_context(|| format!("legacy firewall table {family} {name} is missing"))?;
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
                        family,
                        &name,
                    ],
                    None,
                )
                .await?,
        )?;
        if table.get("comment").is_some() {
            ensure!(
                tagged && table["comment"] == tag.table_comment(),
                "legacy table has a foreign ownership comment"
            );
            observed += &text.replace(&format!("comment \"{}\"", tag.table_comment()), "");
        } else {
            observed += &text;
        }
        tables.push((family, name));
    }
    legacy_syntax::ensure_matches(&expected, &observed).with_context(|| {
        format!(
            "legacy main firewall proof for {tap}; egress ports {:?}",
            update.ports
        )
    })?;
    Ok((expected, tables))
}
