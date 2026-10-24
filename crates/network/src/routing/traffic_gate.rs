use super::{Mutation, Snapshot, Tag, legacy_syntax};
use anyhow::ensure;

pub(super) fn render(tag: &Tag, tap: &str, table: &str) -> String {
    format!(
        "add table netdev {table}pending {{ comment \"{}\"; }}\nadd chain netdev {table}pending ingress {{ type filter hook ingress device \"{tap}\" priority -501; policy drop; }}\n",
        tag.table_comment()
    )
}

// A retained gate must still contain only its original drop chain before it may be reused or removed.
pub(super) async fn ensure_existing(
    mutation: &Mutation,
    snapshot: &Snapshot,
    tag: &Tag,
    tap: &str,
    table: &str,
) -> anyhow::Result<bool> {
    let name = format!("{table}pending");
    let Some(existing) = snapshot.table("netdev", &name) else {
        return Ok(false);
    };
    ensure!(
        existing["comment"] == tag.table_comment(),
        "foreign traffic gate {name}"
    );
    let observed = String::from_utf8(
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
                    &name,
                ],
                None,
            )
            .await?,
    )?;
    let expected = format!(
        "table netdev {name} {{ comment \"{}\"; chain ingress {{ type filter hook ingress device \"{tap}\" priority -501; policy drop; }} }}",
        tag.table_comment()
    );
    legacy_syntax::ensure_matches(&expected, &observed)?;
    Ok(true)
}
