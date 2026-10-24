use crate::{EntryKind, Manifest, RelativePath};
use std::collections::VecDeque;

/// A trusted spelling of a pinned mount root, never a path to open for link resolution.
#[derive(Clone, Debug)]
pub struct LinkRoot(Vec<u8>);

impl LinkRoot {
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        if bytes.first() != Some(&b'/') || bytes.len() > 4096 || bytes.contains(&0) {
            return Err("symlink root must be a bounded absolute path".into());
        }
        let components: Vec<_> = bytes
            .split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty())
            .collect();
        let relative = components.join(&b'/');
        if !relative.is_empty() {
            RelativePath::new(relative.clone())?;
        }
        let mut root = vec![b'/'];
        root.extend(relative);
        Ok(Self(root))
    }
}

/// Absolute filesystem observations become relative wire targets without collapsing `..`.
pub fn normalize_link_target(
    path: &RelativePath,
    target: &[u8],
    root: Option<&LinkRoot>,
) -> Result<Vec<u8>, String> {
    if target.first() != Some(&b'/') {
        path.ensure_safe_link(target)?;
        return Ok(target.to_vec());
    }
    if target.len() > 4096 {
        return Err("target exceeds 4096 bytes".into());
    }
    if target.contains(&0) {
        return Err("target contains an invalid NUL byte".into());
    }
    if target
        .split(|byte| *byte == b'/')
        .any(|part| part.len() > 255)
    {
        return Err("target has a path component longer than 255 bytes".into());
    }
    let root = root.ok_or("cannot verify that this absolute target is inside the mount")?;
    let suffix = if root.0 == b"/" {
        &target[1..]
    } else if target == root.0.as_slice() {
        &[]
    } else {
        target
            .strip_prefix(root.0.as_slice())
            .filter(|suffix| suffix.first() == Some(&b'/'))
            .ok_or("target is outside this mount")?
    };
    let suffix = &suffix[suffix.iter().take_while(|byte| **byte == b'/').count()..];
    let mut relative = b"../".repeat(path.depth() - 1);
    if suffix.is_empty() {
        relative.pop();
    } else {
        relative.extend_from_slice(suffix);
    }
    if relative.is_empty() {
        relative.push(b'.');
    }
    path.ensure_safe_link(&relative)?;
    Ok(relative)
}

/// Resolve every component, including nested relative links, without opening contents.
pub fn ensure_link_chain<F>(path: &RelativePath, target: &[u8], mut lookup: F) -> Result<(), String>
where
    F: FnMut(&RelativePath) -> Result<Option<Vec<u8>>, String>,
{
    path.ensure_safe_link(target)?;
    let mut stack: Vec<Vec<u8>> = path
        .as_bytes()
        .split(|b| *b == b'/')
        .map(<[u8]>::to_vec)
        .collect();
    stack.pop();
    let mut pending: VecDeque<Vec<u8>> = target.split(|b| *b == b'/').map(<[u8]>::to_vec).collect();
    let mut expanded = 0usize;
    while let Some(component) = pending.pop_front() {
        match component.as_slice() {
            b"" | b"." => continue,
            b".." => {
                stack
                    .pop()
                    .ok_or("symlink chain points outside this mount")?;
                continue;
            }
            _ => (),
        }
        stack.push(component);
        let current = RelativePath::new(stack.join(&b'/'))?;
        if let Some(target) = lookup(&current)? {
            current.ensure_safe_link(&target)?;
            expanded += 1;
            if expanded > 128 {
                return Err("symlink chain contains a loop or more than 128 links".into());
            }
            stack.pop();
            for component in target.split(|b| *b == b'/').rev() {
                pending.push_front(component.to_vec());
            }
            if pending.len() > 1024 {
                return Err("symlink chain has more than 1024 pending path components".into());
            }
        }
    }
    Ok(())
}

pub fn ensure_manifest_links(manifest: &Manifest) -> Result<(), String> {
    for (path, entry) in manifest {
        if let EntryKind::Symlink { target } = &entry.kind {
            ensure_link_chain(path, target, |component| {
                Ok(match manifest.get(component).map(|entry| &entry.kind) {
                    Some(EntryKind::Symlink { target }) => Some(target.clone()),
                    _ => None,
                })
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/links_tests.rs"]
mod tests;
