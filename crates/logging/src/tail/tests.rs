#![allow(unsafe_code)]
use super::*;
use std::os::unix::fs::symlink;

/// A VMM log's last line is the start-failure cause: controls replaced, credentials masked,
/// cut to 512 bytes after both, and read without following links or blocking on a FIFO.
#[test]
fn file_tails_are_clean_capped_and_safe_to_open() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("firecracker-stderr.log");
    let text = format!(
        "first\n\n2026 jailer: fetch https://h.test/k?sig={SENTINEL} \x1b[31mfailed\r\n{}\n  \n",
        "\u{7}é".repeat(400)
    );
    std::fs::write(&log, text).unwrap();
    let lines = file_tail(&log, 2, 64 * 1024).unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(
        lines[0],
        "2026 jailer: fetch https://h.test/k?sig=*** \u{fffd}[31mfailed"
    );
    assert!(lines[1].len() <= TAIL_LINE_BYTES && lines[1].starts_with("\u{fffd}é"));
    assert_eq!(file_tail(&log, 1, 4).unwrap(), Vec::<String>::new());

    let link = directory.path().join("link.log");
    symlink(&log, &link).unwrap();
    assert!(file_tail(&link, 1, 4096).is_err());
    let fifo = directory.path().join("fifo.log");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert!(file_tail(&fifo, 1, 4096).is_err());
}
