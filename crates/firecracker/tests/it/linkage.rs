#![allow(unsafe_code)]
use firemage_firecracker::ensure_static;
use std::path::{Path, PathBuf};

const LOADER: &[u8] = b"/lib64/ld-linux-x86-64.so.2\0";

/// A program header: (p_type, p_offset, p_filesz).
type Segment = (u32, u64, u64);

/// An ELF64 LE header of `e_type` whose program header table sits at `phoff`, then the table.
fn elf(e_type: u16, phoff: u64, phnum: u16, segments: &[Segment]) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[16..18].copy_from_slice(&e_type.to_le_bytes());
    bytes[32..40].copy_from_slice(&phoff.to_le_bytes());
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&phnum.to_le_bytes());
    for (kind, offset, size) in segments {
        let mut entry = vec![0; 56];
        entry[..4].copy_from_slice(&kind.to_le_bytes());
        entry[8..16].copy_from_slice(&offset.to_le_bytes());
        entry[32..40].copy_from_slice(&size.to_le_bytes());
        bytes.extend(entry);
    }
    bytes
}

/// A dynamic executable whose `PT_INTERP` names `loader`, stored after one header.
fn dynamic(loader: &[u8], filesz: u64) -> Vec<u8> {
    let mut bytes = elf(3, 64, 1, &[(3, 120, filesz)]);
    bytes.extend(loader);
    bytes
}

fn check(directory: &Path, bytes: &[u8]) -> Result<(), String> {
    let path = directory.join("firecracker");
    std::fs::write(&path, bytes).unwrap();
    ensure_static(&path).map_err(|error| error.to_string())
}

fn directory() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().to_path_buf();
    (directory, path)
}

/// Static-pie (`ET_DYN` with `PT_DYNAMIC`, the release shape) and static non-PIE pass; a
/// `PT_INTERP` fails and names the loader.
#[test]
fn only_a_requested_loader_is_refused() {
    let (_guard, root) = directory();
    check(&root, &elf(3, 64, 2, &[(1, 0, 0), (2, 0, 0)])).unwrap();
    check(&root, &elf(2, 64, 1, &[(1, 0, 0)])).unwrap();
    let error = check(&root, &dynamic(LOADER, LOADER.len() as u64)).unwrap_err();
    assert!(
        error.contains("dynamically linked (loader /lib64/ld-linux-x86-64.so.2)"),
        "{error}"
    );
}

/// Scripts, truncated headers, 32-bit ELFs and relocatable objects are not executables here.
#[test]
fn other_files_are_refused() {
    let (_guard, root) = directory();
    let mut elf32 = elf(2, 64, 0, &[]);
    elf32[4] = 1;
    for bytes in [
        b"#!/bin/sh\nexec true\n".to_vec(),
        elf(3, 64, 0, &[])[..40].to_vec(),
        elf32,
        elf(1, 64, 0, &[]),
    ] {
        let error = check(&root, &bytes).unwrap_err();
        assert!(error.contains("not an ELF64"), "{error}");
    }
}

/// Hostile offsets and counts fail cleanly instead of overflowing or reading past EOF.
#[test]
fn hostile_headers_fail_without_panicking() {
    let (_guard, root) = directory();
    for (bytes, expected) in [
        (elf(3, 4096, 1, &[(1, 0, 0)]), "truncated"),
        (elf(3, u64::MAX - 8, 1, &[(1, 0, 0)]), "truncated"),
        (elf(3, 64, 257, &[(1, 0, 0)]), "invalid"),
        (elf(3, 64, 1, &[(3, u64::MAX, 16)]), "(loader unknown)"),
    ] {
        let error = check(&root, &bytes).unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
    }
    let mut table = elf(3, 64, 1, &[(1, 0, 0)]);
    table[54] = 32;
    assert!(check(&root, &table).unwrap_err().contains("invalid"));
}

/// A long loader is cut to 256 bytes and control characters never reach the message.
#[test]
fn the_loader_path_is_capped_and_sanitized() {
    let (_guard, root) = directory();
    let long = [b'a'; 1000];
    let error = check(&root, &dynamic(&long, long.len() as u64)).unwrap_err();
    assert!(
        error.contains(&format!("(loader {})", "a".repeat(256))),
        "{error}"
    );
    let hostile = b"/lib/\x1b[31mld\n\0";
    let error = check(&root, &dynamic(hostile, hostile.len() as u64)).unwrap_err();
    assert!(
        error.contains("(loader /lib/\u{fffd}[31mld\u{fffd})"),
        "{error}"
    );
}

/// Links and FIFOs are refused without following or blocking.
#[test]
fn only_regular_files_are_read() {
    let (_guard, root) = directory();
    let target = root.join("target");
    std::fs::write(&target, elf(3, 64, 1, &[(1, 0, 0)])).unwrap();
    ensure_static(&target).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(ensure_static(&link).is_err());
    let fifo = root.join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let error = ensure_static(&fifo).unwrap_err().to_string();
    assert!(error.contains("not a regular file"), "{error}");
}
