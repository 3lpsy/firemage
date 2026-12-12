#![allow(unsafe_code)]
use super::{
    GLOBAL_HEADER_LEN, MergedPcap, RECORD_HEADER_LEN, Ring, global_header, on_disk_bytes,
    previous_path,
};
use crate::session::PcapConfig;
use std::{fs, io::Read, path::Path};

fn config(dir: &Path, max_bytes: u64, full_payload: bool) -> PcapConfig {
    PcapConfig {
        path: dir.join("capture.pcap"),
        max_bytes,
        full_payload,
    }
}

/// Minimal pcap reader: (snaplen, records as (incl_len, orig_len)).
fn parse_pcap(bytes: &[u8]) -> (u32, Vec<(u32, u32)>) {
    assert_eq!(&bytes[..4], &[0xd4, 0xc3, 0xb2, 0xa1]);
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 2);
    assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 4);
    assert_eq!(u32::from_le_bytes(bytes[20..24].try_into().unwrap()), 1);
    let snaplen = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    let mut records = Vec::new();
    let mut pos = GLOBAL_HEADER_LEN;
    while pos < bytes.len() {
        let incl = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap());
        let orig = u32::from_le_bytes(bytes[pos + 12..pos + 16].try_into().unwrap());
        pos += RECORD_HEADER_LEN + incl as usize;
        assert!(pos <= bytes.len(), "record overruns the file");
        records.push((incl, orig));
    }
    (snaplen, records)
}

#[test]
fn global_header_layout() {
    let header = global_header(128);
    assert_eq!(&header[..4], &[0xd4, 0xc3, 0xb2, 0xa1]);
    assert_eq!(parse_pcap(&header), (128, vec![]));
}

#[test]
fn ring_rotates_at_half_and_stays_under_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 1_000, false);
    let mut ring = Ring::open(&config).unwrap();
    let frame = [0xabu8; 100];
    for i in 0..40 {
        ring.write(i * 1_000_000, &frame, 100).unwrap();
        ring.flush().unwrap();
        let on_disk = on_disk_bytes(&config.path);
        assert!(on_disk <= 1_000, "write {i}: {on_disk} bytes on disk");
        assert_eq!(ring.bytes(), on_disk);
    }
    let previous = fs::read(previous_path(&config.path)).unwrap();
    let active = fs::read(&config.path).unwrap();
    // 24 + 4 * 116 = 488 fits under the 500-byte half; the fifth record rotates.
    assert_eq!(parse_pcap(&previous).1.len(), 4);
    assert_eq!(parse_pcap(&active).1.len(), 4);
    assert_eq!(parse_pcap(&active).1[0], (100, 100));
}

#[test]
fn snaplen_truncates_records_and_full_payload_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let frame = vec![1u8; 300];
    let truncated = config(dir.path(), 4_096, false);
    let mut ring = Ring::open(&truncated).unwrap();
    ring.write(5, &frame, 1_500).unwrap();
    drop(ring);
    let (snaplen, records) = parse_pcap(&fs::read(&truncated.path).unwrap());
    assert_eq!((snaplen, records), (128, vec![(128, 1_500)]));

    let full = PcapConfig {
        path: dir.path().join("full.pcap"),
        max_bytes: 1 << 20,
        full_payload: true,
    };
    let mut ring = Ring::open(&full).unwrap();
    ring.write(5, &frame, 300).unwrap();
    drop(ring);
    let (snaplen, records) = parse_pcap(&fs::read(&full.path).unwrap());
    assert_eq!((snaplen, records), (65_535, vec![(300, 300)]));
    assert!(
        Ring::open(&config(dir.path(), 100, false)).is_err(),
        "cap too small"
    );
}

#[test]
fn full_payload_keeps_frames_beyond_the_default_read_buffer() {
    use crate::limits::{PCAP_SNAPLEN_FULL, READ_BUFFER, read_buffer};
    assert_eq!(read_buffer(false), READ_BUFFER);
    assert_eq!(read_buffer(true), PCAP_SNAPLEN_FULL as usize);
    let dir = tempfile::tempdir().unwrap();
    let full = PcapConfig {
        path: dir.path().join("gso.pcap"),
        max_bytes: 1 << 20,
        full_payload: true,
    };
    let mut ring = Ring::open(&full).unwrap();
    let frame = vec![7u8; 60_000];
    ring.write(5, &frame[..read_buffer(true).min(frame.len())], 60_000)
        .unwrap();
    drop(ring);
    let (_, records) = parse_pcap(&fs::read(&full.path).unwrap());
    assert_eq!(records, vec![(60_000, 60_000)]);
}

#[test]
fn merged_stream_is_one_pcap_with_both_halves() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 1_000, false);
    let mut ring = Ring::open(&config).unwrap();
    for i in 0..11 {
        ring.write(i, &[i as u8; 100], 100).unwrap();
    }
    drop(ring);
    let previous = parse_pcap(&fs::read(previous_path(&config.path)).unwrap())
        .1
        .len();
    let active = parse_pcap(&fs::read(&config.path).unwrap()).1.len();
    let mut merged = Vec::new();
    MergedPcap::open(&config.path)
        .unwrap()
        .read_to_end(&mut merged)
        .unwrap();
    let (snaplen, records) = parse_pcap(&merged);
    assert_eq!(snaplen, 128);
    assert_eq!(records.len(), previous + active);
    assert_eq!(records.len(), 7, "the oldest half was dropped");
    assert!(merged.len() as u64 <= config.max_bytes);
    assert_eq!(
        merged[GLOBAL_HEADER_LEN + RECORD_HEADER_LEN],
        4,
        "previous half comes first"
    );
}

#[test]
fn merge_without_previous_half_and_without_active_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 4_096, false);
    assert_eq!(
        MergedPcap::open(&config.path).err().map(|e| e.kind()),
        Some(std::io::ErrorKind::NotFound)
    );
    let mut ring = Ring::open(&config).unwrap();
    ring.write(1, &[7u8; 50], 50).unwrap();
    drop(ring);
    let mut merged = Vec::new();
    MergedPcap::open(&config.path)
        .unwrap()
        .read_to_end(&mut merged)
        .unwrap();
    assert_eq!(parse_pcap(&merged).1, vec![(50, 50)]);
    // Reopening resumes the active half without rotating it.
    let ring = Ring::open(&config).unwrap();
    assert_eq!(ring.bytes(), on_disk_bytes(&config.path));
    assert!(!previous_path(&config.path).exists());
}

#[test]
fn repeated_capture_toggles_keep_both_halves_until_capacity_requires_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 1_000, false);
    {
        let mut ring = Ring::open(&config).unwrap();
        for i in 0..5 {
            ring.write(i, &[i as u8; 100], 100).unwrap();
        }
    }
    let previous = fs::read(previous_path(&config.path)).unwrap();
    for i in 5..8 {
        let mut ring = Ring::open(&config).unwrap();
        ring.write(i, &[i as u8; 100], 100).unwrap();
        drop(ring);
        assert_eq!(fs::read(previous_path(&config.path)).unwrap(), previous);
    }
    let mut merged = Vec::new();
    MergedPcap::open(&config.path)
        .unwrap()
        .read_to_end(&mut merged)
        .unwrap();
    assert_eq!(parse_pcap(&merged).1.len(), 8);
    let mut ring = Ring::open(&config).unwrap();
    ring.write(8, &[8; 100], 100).unwrap();
    drop(ring);
    assert_eq!(
        parse_pcap(&fs::read(previous_path(&config.path)).unwrap())
            .1
            .len(),
        4
    );
    assert_eq!(parse_pcap(&fs::read(&config.path).unwrap()).1.len(), 1);
}

#[test]
fn invalid_active_history_is_preserved_on_failed_resume() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 1_000, false);
    let previous = global_header(128).to_vec();
    fs::write(previous_path(&config.path), &previous).unwrap();
    let mut prefix = global_header(128).to_vec();
    super::writer::write_record(&mut prefix, 0, 128, &[1; 10], 10).unwrap();
    let mut invalid_timestamp = super::record_header(1, 10, 10);
    invalid_timestamp[4..8].copy_from_slice(&1_000_000u32.to_le_bytes());
    for active in [
        vec![],
        global_header(128)[..12].to_vec(),
        global_header(65_535).to_vec(),
        [prefix.as_slice(), &super::record_header(1, 129, 129)].concat(),
        [prefix.as_slice(), &super::record_header(1, 10, 9)].concat(),
        [prefix.as_slice(), &invalid_timestamp].concat(),
    ] {
        fs::write(&config.path, &active).unwrap();
        assert_eq!(
            Ring::open(&config).err().unwrap().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(&config.path).unwrap(), active);
        assert_eq!(fs::read(previous_path(&config.path)).unwrap(), previous);
    }
}

#[test]
fn interrupted_record_header_and_payload_keep_the_complete_prefix_in_both_modes() {
    for full in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path(), 1 << 20, full);
        let snaplen = if full { 65_535 } else { 128 };
        let mut prefix = global_header(snaplen).to_vec();
        super::writer::write_record(&mut prefix, 1, snaplen, &[1; 32], 32).unwrap();
        fs::write(previous_path(&config.path), &prefix).unwrap();
        let header = super::record_header(2, 10, 10);
        for tail in [header[..8].to_vec(), [header.as_slice(), &[2; 3]].concat()] {
            fs::write(&config.path, [prefix.as_slice(), &tail].concat()).unwrap();
            let mut ring = Ring::open(&config).unwrap();
            assert_eq!(ring.bytes(), (prefix.len() * 2) as u64);
            assert_eq!(fs::read(&config.path).unwrap(), prefix);
            assert_eq!(fs::read(previous_path(&config.path)).unwrap(), prefix);
            ring.write(3, &[3; 64], 64).unwrap();
            ring.flush().unwrap();
            assert_eq!(
                parse_pcap(&fs::read(&config.path).unwrap()).1,
                vec![(32, 32), (64, 64)]
            );
            assert_eq!(ring.bytes(), on_disk_bytes(&config.path));
        }
    }
}

#[test]
fn crash_between_record_header_and_payload_recovers_complete_history() {
    use std::os::unix::process::ExitStatusExt;
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), 1 << 20, true);
    let previous = global_header(65_535).to_vec();
    fs::write(previous_path(&config.path), &previous).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "pcap::tests::crash_writer", "--nocapture"])
        .env("FIREMAGE_PCAP_CRASH_PATH", dir.path())
        .status()
        .unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let interrupted = fs::read(&config.path).unwrap();
    let complete = GLOBAL_HEADER_LEN + RECORD_HEADER_LEN + 65_500;
    assert_eq!(interrupted.len(), complete + RECORD_HEADER_LEN);
    assert_eq!(
        &interrupted[complete..],
        &super::record_header(2, 100, 100),
        "the second payload never left the killed process's buffer"
    );
    let mut recovered = Ring::open(&config).unwrap();
    assert_eq!(recovered.bytes(), (complete + previous.len()) as u64);
    assert_eq!(fs::read(&config.path).unwrap(), interrupted[..complete]);
    assert_eq!(fs::read(previous_path(&config.path)).unwrap(), previous);
    recovered.write(3, &[3; 100], 100).unwrap();
    recovered.flush().unwrap();
    assert_eq!(
        parse_pcap(&fs::read(&config.path).unwrap()).1,
        vec![(65_500, 65_500), (100, 100)]
    );
}

#[test]
fn crash_writer() {
    let Some(path) = std::env::var_os("FIREMAGE_PCAP_CRASH_PATH") else {
        return;
    };
    let mut ring = Ring::open(&config(Path::new(&path), 1 << 20, true)).unwrap();
    // The second header fills the buffer; its payload flushes that buffer, then stays buffered.
    ring.write(1, &[1; 65_500], 65_500).unwrap();
    ring.write(2, &[2; 100], 100).unwrap();
    unsafe { libc::raise(libc::SIGKILL) };
    unreachable!("SIGKILL returned");
}
