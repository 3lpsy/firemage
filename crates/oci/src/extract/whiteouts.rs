use super::{
    filesystem::{Root, remove},
    metadata::ExtractionBudget,
};
use anyhow::Result;
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags},
    io::Errno,
};
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub(super) enum Whiteout {
    Remove(PathBuf),
    Opaque(PathBuf),
}

pub(super) fn parse(path: &Path) -> Result<Option<Whiteout>> {
    let Some(name) = path.file_name() else {
        return Ok(None);
    };
    let Some(target) = name.as_bytes().strip_prefix(b".wh.") else {
        return Ok(None);
    };
    let parent = path.parent().unwrap_or(Path::new(""));
    if target == b".wh..opq" {
        return Ok(Some(Whiteout::Opaque(parent.to_owned())));
    }
    if !(!target.is_empty() && target != b"." && target != b".." && !target.starts_with(b".wh.")) {
        return Err(firemage_errors::upstream!("invalid OCI whiteout target"));
    };
    Ok(Some(Whiteout::Remove(
        parent.join(OsStr::from_bytes(target)),
    )))
}

pub(super) fn apply(root: &Root, whiteout: Whiteout, budget: &mut ExtractionBudget) -> Result<()> {
    let result = match whiteout {
        Whiteout::Remove(path) => root.location(&path, false).and_then(|location| {
            remove(&location)?;
            budget.forget(&location.path);
            Ok(())
        }),
        Whiteout::Opaque(path) => opaque(root, &path, budget),
    };
    match result {
        Err(error) if error.downcast_ref::<Errno>() == Some(&Errno::NOENT) => Ok(()),
        other => other,
    }
}

// Clears the directory at `path` itself; a lower symlink or file there is removed, never followed.
fn opaque(root: &Root, path: &Path, budget: &mut ExtractionBudget) -> Result<()> {
    let (fd, physical) = if path.as_os_str().is_empty() {
        root.directory(path, false)?
    } else {
        let location = root.location(path, false)?;
        let stat = fs::statat(&location.parent, &location.name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
            remove(&location)?;
            budget.forget(&location.path);
            return Ok(());
        }
        let fd = fs::openat(
            &location.parent,
            &location.name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        (fd, location.path)
    };
    for entry in fs::Dir::read_from(&fd)? {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name == "." || name == ".." {
            continue;
        }
        let location = root.location(&physical.join(name), false)?;
        remove(&location)?;
        budget.forget(&location.path);
    }
    Ok(())
}
