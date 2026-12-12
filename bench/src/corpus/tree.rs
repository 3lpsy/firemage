#![allow(unsafe_code)]
use super::generator::{BLOCK, STAMP_NS, block, set_times, write_file, write_raw};
use crate::error::{Failure, Outcome};
use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::Path;

/// A generated tree: `d####/f######` files, or the SDK's `pkg-####/generated/type-######.rs`.
pub fn tree(
    root: &Path,
    count: u64,
    size: u64,
    sdk: bool,
    whole_seconds: bool,
    duplicate: bool,
) -> Outcome<()> {
    fs::create_dir_all(root)?;
    for index in 0..count {
        let name = if sdk {
            format!("pkg-{:04}/generated/type-{index:06}.rs", index / 100)
        } else {
            format!("d{:04}/f{index:06}", index / 256)
        };
        write_file(&root.join(name), size, index, duplicate)?;
    }
    let stamp = if whole_seconds {
        STAMP_NS / 1_000_000_000 * 1_000_000_000
    } else {
        STAMP_NS
    };
    stamp_tree(root, stamp)
}

/// Bottom-up timestamps for every file and directory, as `os.walk(topdown=False)` visited them.
fn stamp_tree(directory: &Path, stamp: i64) -> Outcome<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            stamp_tree(&entry.path(), stamp)?;
        } else {
            set_times(&entry.path(), stamp)?;
        }
    }
    set_times(directory, stamp)
}

/// Sockets a special corpus keeps bound; dropping them closes the listeners.
pub type Held = Vec<UnixListener>;

/// Special corpora: sparse files, hardlinks, long or non-UTF-8 names, links, sockets and limits.
pub fn special(root: &Path, kind: &str, maximum: u64) -> Outcome<Held> {
    tree(root, 8, 1024, false, false, false)?;
    let mut held = Vec::new();
    match kind {
        "sparse" => {
            let mut output = fs::File::create(root.join("sparse"))?;
            output.write_all(&block(100, 0))?;
            output.seek(SeekFrom::Start(maximum - BLOCK as u64))?;
            output.write_all(&block(100, 1))?;
            fs::set_permissions(root.join("sparse"), fs::Permissions::from_mode(0o644))?;
        }
        "hardlinks" => {
            write_file(&root.join("inode"), maximum - 1, 101, false)?;
            for index in 0..8 {
                fs::hard_link(root.join("inode"), root.join(format!("link-{index}")))?;
            }
        }
        "names" => {
            let mut long = root.to_path_buf();
            for _ in 0..7 {
                long.push(format!("segment-{}", "x".repeat(112)));
            }
            write_file(&long.join("n".repeat(250)), 4096, 102, false)?;
            let mut invalid = root.as_os_str().as_bytes().to_vec();
            invalid.extend_from_slice(b"/invalid-\xff");
            write_raw(&invalid, 123, 103)?;
        }
        "symlinks" => {
            symlink("d0000/f000000", root.join("relative-link"))?;
            symlink("d0000", root.join("directory-link"))?;
            symlink("absent", root.join("dangling-link"))?;
        }
        "sockets" => {
            for index in 0..160 {
                held.push(UnixListener::bind(root.join(format!("socket-{index:03}")))?);
            }
        }
        "oversized" => {
            for index in 0..160 {
                let path = root.join(format!("oversized-{index:03}"));
                fs::File::create(&path)?.set_len(maximum + 1)?;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
            }
        }
        "near-file-limit" => {
            write_file(&root.join("near-limit"), maximum - 1, 104, false)?;
        }
        "protection" => {
            for (index, name) in ["retained-size", "retained-link", "external-hardlink"]
                .into_iter()
                .enumerate()
            {
                write_file(&root.join(name), 64, 400 + index as u64, false)?;
            }
        }
        other => return Err(Failure::failed(format!("unknown special corpus: {other}"))),
    }
    Ok(held)
}

/// One interactive edit of file `ordinal` (or its directory for subtree moves).
pub fn mutate(root: &Path, operation: &str, ordinal: u64) -> Outcome<()> {
    let path = root.join(format!("d{:04}/f{ordinal:06}", ordinal / 256));
    match operation {
        "edit" => {
            write_file(&path, 4096, 100_000 + ordinal, false)?;
        }
        "mode" => fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?,
        "xattr" => set_xattr(&path, "user.firemage-bench", ordinal.to_string().as_bytes())?,
        "rename" => fs::rename(&path, root.join(format!("renamed-{ordinal}")))?,
        "subtree" => fs::rename(
            root.join(format!("d{ordinal:04}")),
            root.join(format!("moved-{ordinal}")),
        )?,
        "delete" => fs::remove_file(&path)?,
        other => return Err(Failure::failed(other.to_owned())),
    }
    Ok(())
}

pub fn set_xattr(path: &Path, name: &str, value: &[u8]) -> Outcome<()> {
    let path =
        std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    let name = std::ffi::CString::new(name).map_err(std::io::Error::other)?;
    // SAFETY: valid C strings and a value buffer of the given length.
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
