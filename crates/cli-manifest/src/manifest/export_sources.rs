use firemage_runtime::Runtime;
use firemage_wire::{OutboundRoute, RemoteResourceSource, ResourceSourceKind};

pub(super) async fn source(
    runtime: &Runtime,
    owner: &str,
    kind: ResourceSourceKind,
    id: &str,
) -> anyhow::Result<Option<RemoteResourceSource>> {
    let Some(row) = firemage_queries::resource_source(&runtime.db, kind, id).await? else {
        return Ok(None);
    };
    if row.owner_id != owner {
        return Ok(None);
    }
    let mut source: RemoteResourceSource = serde_json::from_str(&row.source)?;
    if let OutboundRoute::Proxy { proxy } = &mut source.connection.route {
        *proxy = firemage_queries::upstream_proxy(&runtime.db, owner, proxy)
            .await?
            .alias;
    }
    source.validate()?;
    Ok(Some(source))
}

pub(super) fn digest(mut file: std::fs::File) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let size = file.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(hex::encode(hash.finalize()))
}
