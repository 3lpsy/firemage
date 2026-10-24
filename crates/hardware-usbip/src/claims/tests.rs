use super::{Store, UsbServiceClaims, claim_lock};
use crate::{
    UsbHost,
    tests::{device, fixture},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

fn peer(host: &UsbHost) -> UsbHost {
    UsbHost {
        sysfs: host.sysfs.clone(),
        boot: host.boot,
        observations: Default::default(),
        is_fixture: true,
    }
}

#[test]
fn independent_instances_share_services_and_exclude_raw_in_both_orders() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("first"), 2);
    device(temporary.path(), "3-2", Some("second"), 3);
    let keys: Vec<_> = host
        .inventory()
        .unwrap()
        .devices
        .into_iter()
        .map(|item| item.key)
        .collect();
    let peer = peer(&host);
    let first = host.claim_service_devices(&keys[..1]).unwrap();
    let second = peer.claim_service_devices(&keys[..1]).unwrap();
    assert!(claim_lock(&peer, &keys[0]).is_err());
    let other = claim_lock(&peer, &keys[1]).unwrap();
    assert!(host.claim_service_devices(&keys[1..]).is_err());
    drop(first);
    assert!(claim_lock(&peer, &keys[0]).is_err());
    drop(second);
    let raw = claim_lock(&host, &keys[0]).unwrap();
    assert!(peer.claim_service_devices(&keys[..1]).is_err());
    drop((raw, other));
    peer.claim_service_devices(&keys).unwrap();
}

#[test]
fn unknown_services_and_raw_leases_exclude_each_other_across_instances() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", None, 2);
    device(temporary.path(), "3-2", None, 3);
    let keys: Vec<_> = host
        .inventory()
        .unwrap()
        .devices
        .into_iter()
        .map(|item| item.key)
        .collect();
    let store = Store::host(&host).unwrap();
    let first = UsbServiceClaims::unknown(&store).unwrap();
    let second = UsbServiceClaims::unknown(&Store::host(&peer(&host)).unwrap()).unwrap();
    assert!(claim_lock(&host, &keys[0]).is_err());
    let known = host.claim_service_devices(&keys).unwrap();
    drop(first);
    assert!(claim_lock(&host, &keys[0]).is_err());
    drop((second, known));
    let raw = claim_lock(&host, &keys[0]).unwrap();
    let other = claim_lock(&peer(&host), &keys[1]).unwrap();
    assert!(UsbServiceClaims::unknown(&store).is_err());
    drop(raw);
    assert!(UsbServiceClaims::unknown(&store).is_err());
    drop(other);
    UsbServiceClaims::unknown(&store).unwrap();
}

#[test]
fn service_claims_validate_connection_identity_and_release_partial_admission() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", None, 2);
    device(temporary.path(), "3-2", None, 3);
    let keys: Vec<_> = host
        .inventory()
        .unwrap()
        .devices
        .into_iter()
        .map(|item| item.key)
        .collect();
    fs::write(temporary.path().join("devices/3-2/devnum"), "4").unwrap();
    assert!(host.claim_service_devices(&keys).is_err());
    claim_lock(&host, &keys[0]).unwrap();
    claim_lock(&host, &keys[1]).unwrap();
}

#[test]
fn claim_paths_reject_symlinks_hardlinks_and_writable_permissions() {
    let (temporary, host) = fixture();
    let store = Store::host(&host).unwrap();
    let root = temporary.path().join("locks");
    let outside = temporary.path().join("outside");
    fs::write(&outside, b"").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(root.join("admission")).unwrap();
    symlink(&outside, root.join("admission")).unwrap();
    assert!(store.lock("admission", libc::LOCK_EX).is_err());
    fs::remove_file(root.join("admission")).unwrap();
    fs::hard_link(&outside, root.join("admission")).unwrap();
    assert!(store.lock("admission", libc::LOCK_EX).is_err());
    fs::remove_file(root.join("admission")).unwrap();
    let file = store.lock("admission", libc::LOCK_EX).unwrap();
    drop(file);
    fs::set_permissions(root.join("admission"), fs::Permissions::from_mode(0o622)).unwrap();
    assert!(store.lock("admission", libc::LOCK_EX).is_err());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(Store::host(&host).is_err());
}

#[test]
fn replaced_claim_directory_cannot_issue_locks_from_its_old_descriptor() {
    let (temporary, host) = fixture();
    let store = Store::host(&host).unwrap();
    fs::rename(temporary.path().join("locks"), temporary.path().join("old")).unwrap();
    let replacement = Store::host(&host).unwrap();
    assert!(store.lock("admission", libc::LOCK_EX).is_err());
    replacement.lock("admission", libc::LOCK_EX).unwrap();
}

#[test]
fn readonly_service_participants_require_provisioning_and_exclude_raw() {
    let (temporary, host) = fixture();
    let path = temporary.path().join("locks");
    assert!(Store::open_mode(&path, true, false).is_err());
    Store::host(&host).unwrap();
    let reader = Store::open_mode(&path, true, false).unwrap();
    assert!(reader.lock("3-1", libc::LOCK_SH).is_err());
    let unknown = UsbServiceClaims::unknown(&reader).unwrap();
    device(temporary.path(), "3-1", None, 2);
    let key = host.inventory().unwrap().devices.remove(0).key;
    assert!(claim_lock(&host, &key).is_err());
    drop(unknown);
    let raw = claim_lock(&host, &key).unwrap();
    assert!(UsbServiceClaims::unknown(&reader).is_err());
    drop(raw);
    UsbServiceClaims::unknown(&reader).unwrap();
    assert_eq!(
        fs::metadata(path.join("admission"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    fs::remove_file(path.join("admission")).unwrap();
    assert!(UsbServiceClaims::unknown(&reader).is_err());
}
