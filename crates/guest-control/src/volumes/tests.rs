use super::{
    grow::grown_blocks,
    mount::{Device, is_mounted, select},
    superblock::label,
};
use firemage_guest_protocol::GuestVolume;

fn superblock(label_bytes: &[u8], magic: [u8; 2]) -> Vec<u8> {
    let mut block = vec![0u8; 1024];
    block[0x38..0x3a].copy_from_slice(&magic);
    block[0x78..0x78 + label_bytes.len()].copy_from_slice(label_bytes);
    block
}

#[test]
fn superblock_label_requires_the_ext_magic() {
    assert_eq!(
        label(&superblock(b"cache", [0x53, 0xef])),
        Some(&b"cache"[..])
    );
    assert_eq!(
        label(&superblock(b"0123456789abcdef", [0x53, 0xef])),
        Some(&b"0123456789abcdef"[..])
    );
    assert_eq!(label(&superblock(b"cache", [0, 0])), None);
    assert_eq!(label(&[0u8; 64]), None);
}

#[test]
fn volumes_need_exactly_one_labeled_disk() {
    let device = |name: &str, label: Option<&str>| Device {
        path: format!("/dev/{name}").into(),
        number: "254:0".into(),
        label: label.map(|label| label.as_bytes().to_vec()),
    };
    let volume = GuestVolume {
        name: "cache".into(),
        guest_path: "/cache".into(),
    };
    let devices = [
        device("vda", Some("rootfs")),
        device("vdb", Some("firemage-seed")),
        device("vdc", None),
        device("vdd", Some("cache")),
    ];
    assert_eq!(
        select(&devices, &volume).unwrap().path.to_str(),
        Some("/dev/vdd")
    );
    assert!(select(&devices[..3], &volume).is_err());
    let twice = [device("vdc", Some("cache")), device("vdd", Some("cache"))];
    assert!(
        select(&twice, &volume)
            .unwrap_err()
            .to_string()
            .contains("more than one")
    );
}

#[test]
fn mountinfo_matches_device_and_unescaped_target() {
    let mountinfo = "22 1 254:0 / / rw,relatime - ext4 /dev/vda rw\n\
        40 22 254:48 / /var/lib/my\\040cache rw,nosuid,nodev - ext4 /dev/vdd rw\n";
    assert!(is_mounted(mountinfo, "254:48", "/var/lib/my cache"));
    assert!(!is_mounted(mountinfo, "254:32", "/var/lib/my cache"));
    assert!(!is_mounted(mountinfo, "254:48", "/var/lib/my"));
    assert!(is_mounted(mountinfo, "254:0", "/"));
}

// A disk the host enlarged grows the filesystem to whole blocks; an equal or partial one does not.
#[test]
fn a_larger_disk_grows_the_filesystem_to_whole_blocks() {
    assert_eq!(grown_blocks(2 << 30, 4096, 262_144), Some(524_288));
    assert_eq!(grown_blocks(1 << 30, 4096, 262_144), None);
    assert_eq!(grown_blocks((1 << 30) + 4095, 4096, 262_144), None);
    assert_eq!(grown_blocks(1 << 30, 0, 0), None);
}
