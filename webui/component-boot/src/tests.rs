use crate::{apply_userdata, candidates};
use firemage_wire::FileAsset;
use serde_json::json;

fn asset(id: &str, filename: &str, size_bytes: u64) -> FileAsset {
    FileAsset {
        source_kind: Default::default(),
        resolved_commit: None,
        id: id.into(),
        alias: id.into(),
        filename: filename.into(),
        size_bytes,
        sha256: "0".repeat(64),
        created_at: 0,
        updated_at: 0,
        vm_count: 0,
    }
}

#[test]
fn userdata_pickers_hide_binaries_and_large_files_but_keep_the_choice() {
    let mut git = asset("repo", "setup.sh", 100);
    git.source_kind = firemage_wire::AssetSourceKind::Git;
    let rows = [
        git,
        asset("init", "init.sh", 1536),
        asset("disk", "rootfs.ext4", 512),
        asset("huge", "notes.txt", 5 * 1024 * 1024),
    ];
    let (shown, hidden) = candidates(&rows, "");
    assert_eq!(
        shown.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["init"]
    );
    assert_eq!(hidden, 3);
    let (shown, hidden) = candidates(&rows, "disk");
    assert_eq!(shown.len(), 2);
    assert_eq!(hidden, 2);
    let (shown, _) = candidates(&rows, "repo");
    assert!(!shown.iter().any(|asset| asset.id == "repo"));
}

#[test]
fn one_userdata_source_is_saved_and_the_other_removed() {
    let mut spec = json!({"name": "vm", "userdata": "echo old", "userdata_asset": "a"});
    apply_userdata(&mut spec, true, "echo kept in form", "asset-id", false).unwrap();
    assert_eq!(spec, json!({"name": "vm", "userdata_asset": "asset-id"}));
    apply_userdata(&mut spec, false, "echo new", "asset-id", false).unwrap();
    assert_eq!(spec, json!({"name": "vm", "userdata": "echo new"}));
    apply_userdata(&mut spec, false, "", "", false).unwrap();
    assert_eq!(spec, json!({"name": "vm"}));
    assert!(apply_userdata(&mut spec, true, "", "", false).is_err());
    apply_userdata(&mut spec, true, "echo draft", "", true).unwrap();
    assert_eq!(spec, json!({"name": "vm", "userdata_asset": ""}));
}
