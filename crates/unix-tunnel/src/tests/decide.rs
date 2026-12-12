#![allow(unsafe_code)]
use super::super::*;
use anyhow::Result;

fn facts(owner: u32) -> SocketFacts {
    SocketFacts {
        path: "/run/fixture/socket".into(),
        ancestors: vec![
            DirectoryFacts {
                path: "/".into(),
                uid: 0,
                mode: 0o40755,
            },
            DirectoryFacts {
                path: "/run/fixture".into(),
                uid: 0,
                mode: 0o40755,
            },
        ],
        owner,
        device: 7,
        inode: 42,
    }
}
fn discover(facts: &SocketFacts, pinned: Option<&PinnedPeer>) -> Result<Peer> {
    decide(facts, None, 1000, &ReservedPeers::default(), pinned)
}

#[test]
fn the_socket_owner_is_discovered_behind_trusted_directories() {
    let peer = discover(&facts(140), None).unwrap();
    assert_eq!((peer.uid, peer.source), (140, PeerSource::Discovered));
    let mut writable = facts(140);
    writable.ancestors[1].uid = 1000;
    writable.ancestors[1].mode = 0o40775;
    let error = discover(&writable, None).unwrap_err().to_string();
    assert!(
        error.contains("directory /run/fixture is owned by uid 1000 with mode 0775"),
        "{error}"
    );
    let mut owned = facts(140);
    owned.ancestors[1].uid = 140;
    discover(&owned, None).unwrap();
}

#[test]
fn a_pinned_inode_keeps_its_owner_and_a_new_inode_is_rediscovered() {
    let pin = PinnedPeer {
        device: 7,
        inode: 42,
        uid: 0,
    };
    let error = discover(&facts(140), Some(&pin)).unwrap_err().to_string();
    assert!(
        error.contains("owner changed from uid 0 to uid 140"),
        "{error}"
    );
    let replaced = PinnedPeer { inode: 41, ..pin };
    assert_eq!(discover(&facts(140), Some(&replaced)).unwrap().uid, 140);
}

#[test]
fn reserved_identities_are_refused_unless_configured() {
    let reserved = ReservedPeers::default().uid(65534).range(100_000, 10);
    for (owner, needle) in [
        (1000, "connector identity"),
        (65534, "reserved"),
        (100_009, "reserved"),
    ] {
        let error = decide(&facts(owner), None, 1000, &reserved, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(needle), "{owner}: {error}");
        let explicit = decide(&facts(owner), Some(owner), 1000, &reserved, None).unwrap();
        assert_eq!(explicit.source, PeerSource::Configured);
    }
    assert!(!reserved.is_reserved(100_010) && !reserved.is_reserved(99_999));
}

#[test]
fn diagnostics_name_the_expected_and_observed_identities() {
    let mismatch = diagnose(&facts(140), 0, Some(140));
    assert!(
        mismatch.contains("expected peer uid 0, found socket owner uid 140 and listener uid 140")
            && mismatch.contains("set peer_uid = 140"),
        "{mismatch}"
    );
    let split = diagnose(&facts(140), 140, Some(0));
    assert!(
        split.contains("socket owner uid 140 differs from listener uid 0"),
        "{split}"
    );
    let owner = diagnose(&facts(140), 0, None);
    assert!(
        owner.contains("expected peer uid 0, found socket owner uid 140"),
        "{owner}"
    );
}

#[test]
#[ignore = "requires a home directory without shared-writable ancestors"]
fn inspection_reports_owner_and_ancestors_and_observation_never_pins() {
    let owner = unsafe { libc::getuid() };
    let base: std::path::PathBuf = if owner == 0 {
        "/run".into()
    } else {
        std::env::var_os("HOME").unwrap().into()
    };
    let directory = tempfile::tempdir_in(base).unwrap();
    let path = directory.path().join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let inspection = inspect(&path).unwrap();
    assert_eq!(inspection.facts.owner, owner);
    assert_eq!(
        inspection.facts.ancestors.last().unwrap().path,
        directory.path()
    );
    let endpoint = HostEndpoint {
        path: path.clone(),
        uid: owner.wrapping_add(1).max(1),
        gid: 1,
        peer_uid: None,
        reserved: ReservedPeers::default(),
    };
    let observation = observe_endpoint(&endpoint);
    assert_eq!(observation.status, "present", "{:?}", observation.error);
    assert_eq!(observation.peer.unwrap().uid, owner);
    assert!(pins::pinned(&path).unwrap().is_none());
    let missing = HostEndpoint {
        path: directory.path().join("absent"),
        ..endpoint
    };
    assert_eq!(observe_endpoint(&missing).status, "missing");
}
