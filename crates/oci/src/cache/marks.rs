use super::{
    Source,
    store::{MAX_MARKS, Shared, is_missing},
};
use firemage_catalog_files::Directory;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::Read, sync::PoisonError};

/// One source's marker file: its display name and each digest it served that Firemage
/// verified. Marks are written only with `Shared::marks` held, which prune's sweep also takes.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Marks {
    pub name: String,
    pub digests: BTreeSet<String>,
}

/// `None` when the source has no file; an unreadable file reads as empty and is rewritten.
pub(super) fn read(sources: &Directory, key: &str) -> anyhow::Result<Option<Marks>> {
    let file = match sources.file(key) {
        Ok(file) => file,
        Err(error) if is_missing(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_MARKS + 1).read_to_end(&mut bytes)?;
    let mut marks: Marks = serde_json::from_slice(&bytes).unwrap_or_default();
    marks
        .digests
        .retain(|digest| crate::registry::ensure_digest(digest).is_ok());
    Ok(Some(marks))
}

pub(super) fn is_marked(
    sources: &Directory,
    source: &Source,
    digest: &str,
) -> anyhow::Result<bool> {
    Ok(read(sources, source.key())?.is_some_and(|marks| marks.digests.contains(digest)))
}

/// Records that `source` served the verified blob `digest`.
pub(super) fn mark(shared: &Shared, source: &Source, digest: &str) -> anyhow::Result<()> {
    let _marks = shared.marks.lock().unwrap_or_else(PoisonError::into_inner);
    let existing = read(&shared.sources, source.key())?;
    let exists = existing.is_some();
    let mut marks = existing.unwrap_or_default();
    if marks.name == source.name() && marks.digests.contains(digest) {
        return Ok(());
    }
    marks.name = source.name().to_owned();
    marks.digests.insert(digest.to_owned());
    write(&shared.sources, source.key(), &marks, exists)
}

pub(super) fn write(
    sources: &Directory,
    key: &str,
    marks: &Marks,
    exists: bool,
) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(marks)?;
    if exists {
        sources.overwrite(key, &bytes)
    } else {
        sources.upload(key, &bytes)
    }
}
