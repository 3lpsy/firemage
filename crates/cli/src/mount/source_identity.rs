use serde::{Deserialize, Serialize};
use std::path::Path;

/// Identity of a connected directory, kept in `--state`. Another directory (a new inode,
/// a fresh checkout, another machine) gets a new identity, which the server refuses to
/// match against old baselines without `--rebind`.
#[derive(Serialize, Deserialize)]
struct Stored {
    device: u64,
    inode: u64,
    identity: String,
}

pub(super) fn ensure(state: &Path, root: (u64, u64)) -> anyhow::Result<String> {
    let path = state.join("source-identity.json");
    let stored = match std::fs::read(&path) {
        Ok(bytes) if bytes.len() <= 4096 => serde_json::from_slice::<Stored>(&bytes).ok(),
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(stored) = stored.filter(|stored| {
        (stored.device, stored.inode) == root && firemage_wire::is_tree_identity(&stored.identity)
    }) {
        return Ok(stored.identity);
    }
    let stored = Stored {
        device: root.0,
        inode: root.1,
        identity: uuid::Uuid::new_v4().to_string(),
    };
    firemage_config::write_private(&path, &serde_json::to_vec(&stored)?)?;
    Ok(stored.identity)
}
