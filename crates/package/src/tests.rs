use sha2::{Digest, Sha256};
use std::io::Cursor;

fn append(file: &mut Vec<u8>, magic: &[u8; 8], data: &[u8]) {
    file.extend_from_slice(data);
    file.extend_from_slice(magic);
    file.extend_from_slice(&(data.len() as u64).to_le_bytes());
    file.extend_from_slice(&Sha256::digest(data));
}

#[test]
fn load_only_the_bounded_guest_attached_to_this_executable() {
    let mut file = vec![0; 128];
    let guest = b"static guest bytes";
    append(&mut file, b"FCHELP01", guest);
    append(&mut file, b"FCWEBUI1", b"web archive bytes");
    let size = file.len() as u64;
    assert_eq!(
        crate::payload::read_guest(&mut Cursor::new(&file), size).unwrap(),
        guest
    );
    for pos in [
        128,
        128 + guest.len(),
        128 + guest.len() + 8,
        file.len() - 48,
        file.len() - 40,
    ] {
        let mut damaged = file.clone();
        damaged[pos] ^= 0xff;
        assert!(crate::payload::read_guest(&mut Cursor::new(damaged), size).is_err());
    }
    assert!(crate::payload::read_guest(&mut Cursor::new(&file), size - 1).is_err());
}

fn web_archive(name: &str, data: &[u8]) -> Vec<u8> {
    let mut archive = Vec::new();
    let manifest = serde_json::json!({"schema":2,"version":"1","build_key":format!("sha256:{}", "a".repeat(64)),
        "files":{(name):{"size":data.len(),"sha256":format!("sha256:{}",hex::encode(Sha256::digest(data)))}}});
    for (name, bytes) in [
        ("bundle.json".to_string(), manifest.to_string().into_bytes()),
        (format!("files/{name}"), data.to_vec()),
    ] {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[124..136].copy_from_slice(format!("{:011o}\0", bytes.len()).as_bytes());
        header[148..156].fill(b' ');
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        let checksum: u32 = header.iter().copied().map(u32::from).sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(&bytes);
        archive.resize(archive.len().next_multiple_of(512), 0);
    }
    archive.resize(archive.len() + 1024, 0);
    archive
}

#[test]
fn web_archive_rejects_corruption_wrong_version_truncation_and_unlisted_files() {
    let tar = web_archive("index.html", b"fixture index");
    let read = |data: Vec<u8>, version| crate::archive::decode(bytes::Bytes::from(data), version);
    let files = read(tar.clone(), "1").unwrap();
    assert_eq!(files["index.html"].body.as_ref(), b"fixture index");
    assert!(read(tar.clone(), "2").is_err());
    let mut short = tar.clone();
    short.truncate(1025);
    assert!(read(short, "1").is_err());
    let mut damaged = tar.clone();
    let offset = damaged
        .windows(13)
        .position(|bytes| bytes == b"fixture index")
        .unwrap();
    damaged[offset] ^= 1;
    assert!(read(damaged, "1").is_err());
    let mut extra = tar;
    extra.extend_from_slice(&[0u8; 512]);
    assert!(read(extra, "1").is_err());
}
