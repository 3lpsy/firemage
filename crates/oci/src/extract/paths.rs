use anyhow::Result;
use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};

pub(super) fn archive_path(path: &Path) -> Result<PathBuf> {
    if !(path.as_os_str().as_bytes().len() <= 4096) {
        return Err(firemage_errors::upstream!("OCI path exceeds 4096 bytes"));
    };
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => {
                if !(!name.as_bytes().contains(&0)) {
                    return Err(firemage_errors::upstream!("OCI path contains NUL"));
                };
                clean.push(name);
            }
            _ => {
                return Err(firemage_errors::upstream!(
                    "OCI archive path must be relative without parent traversal"
                ));
            }
        }
    }
    if !(clean.components().count() <= 128) {
        return Err(firemage_errors::upstream!(
            "OCI path exceeds 128 components"
        ));
    };
    Ok(clean)
}

pub(super) fn link_components(path: &Path) -> Result<Vec<OsString>> {
    if !(path.as_os_str().as_bytes().len() <= 4096) {
        return Err(firemage_errors::upstream!("OCI link exceeds 4096 bytes"));
    };
    if !(!path.as_os_str().as_bytes().contains(&0)) {
        return Err(firemage_errors::upstream!("OCI link contains NUL"));
    };
    if !(!path.as_os_str().is_empty()) {
        return Err(firemage_errors::upstream!("OCI link target is empty"));
    };
    let components: Vec<_> = path
        .components()
        .filter_map(|part| match part {
            Component::RootDir | Component::CurDir => None,
            Component::ParentDir => Some(OsString::from("..")),
            Component::Normal(name) => Some(name.to_owned()),
            Component::Prefix(_) => None,
        })
        .collect();
    if !(components.len() <= 128) {
        return Err(firemage_errors::upstream!(
            "OCI link exceeds 128 components"
        ));
    };
    Ok(components)
}
