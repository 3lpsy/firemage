use crate::{App, identity::Identity};

/// Fails once the source's credential, definition or lease is no longer the one that opened it.
pub(super) async fn ensure_current(
    app: &App,
    identity: &Identity,
    id: &str,
    epoch: u64,
    revision: i64,
) -> anyhow::Result<()> {
    let (user, credential) =
        firemage_queries::authenticate_id(&app.runtime.reads, &identity.credential.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("mount credential expired or revoked"))?;
    anyhow::ensure!(
        user.id == identity.user.id && credential.id == identity.credential.id,
        "mount credential changed"
    );
    let row = firemage_queries::mount_owned(&app.runtime.db, &user.id, id).await?;
    anyhow::ensure!(
        row.revision == revision,
        "mount definition changed; reconnect source"
    );
    anyhow::ensure!(
        app.remote_mounts
            .leases
            .lock()
            .await
            .get(id)
            .is_some_and(|(current, _)| *current == epoch),
        "mount source lease replaced"
    );
    Ok(())
}

/// The next lease epoch of a mount source, kept on disk so a restart never reuses one.
pub(super) fn next_epoch(runtime: &firemage_runtime::Runtime, id: &str) -> anyhow::Result<u64> {
    firemage_wire::ensure_asset_id(id)?;
    let directory = runtime.config.data_dir().join("mount-leases");
    std::fs::create_dir_all(&directory)?;
    let path = directory.join(id);
    let previous = match read_epoch(&path) {
        Ok(value) if value.len() <= 20 => value.parse::<u64>()?,
        Ok(_) => anyhow::bail!("invalid mount lease epoch"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    let next = previous
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("mount lease epoch exhausted"))?;
    firemage_config::write_private(&path, next.to_string().as_bytes())?;
    Ok(next)
}

fn read_epoch(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut value = String::new();
    std::fs::File::open(path)?
        .take(21)
        .read_to_string(&mut value)?;
    Ok(value)
}
