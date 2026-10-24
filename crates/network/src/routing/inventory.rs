use super::{RoutingContext, Tag};

/// Read-only candidates; every mutation later revalidates the index/tag under the namespace lock.
pub async fn owned_network_ids(context: &RoutingContext) -> anyhow::Result<Vec<String>> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir("/sys/class/net")? {
        let entry = entry?;
        let alias = match std::fs::read_to_string(entry.path().join("ifalias")) {
            Ok(alias) => alias,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if !alias.starts_with("fmtap1|") {
            continue;
        }
        let tag = Tag::parse(alias.trim())?;
        if tag.context.installation == context.installation {
            ids.push(tag.id.to_string());
        }
    }
    Ok(ids)
}
