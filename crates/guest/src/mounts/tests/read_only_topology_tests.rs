use super::*;

fn topology(extra: &str) -> Topology {
    let mounts = format!(
        "1 0 8:1 / / rw - ext4 /dev/vda rw\n2 1 8:1 /input /run/firemage-mounts/roots/backing rw - ext4 /dev/vda rw\n3 1 8:1 /input /input ro - ext4 /dev/vda rw\n{extra}"
    );
    Topology {
        snapshot: Snapshot::parse(mounts.into_bytes()).unwrap(),
        baseline: 1,
        protected: vec![],
        managed: BTreeMap::from([(2, 1), (3, 1)]),
    }
}

#[test]
fn proven_bind_views_allow_the_original_mount_without_allowing_another_alias() {
    let trusted = topology("");
    for id in [1, 2, 3] {
        assert!(trusted.ensure_mount_supported(id).is_ok());
    }
    assert!(trusted.snapshot.records[&3].read_only);
    for extra in [
        "4 1 8:1 /input /untrusted rw - ext4 /dev/vda rw\n",
        "4 1 8:1 / /whole-filesystem rw - ext4 /dev/vda rw\n",
    ] {
        let aliased = topology(extra);
        for id in [1, 2, 3, 4] {
            assert!(aliased.ensure_mount_supported(id).is_err());
        }
    }
}
