use super::KeyDraft;
use serde_json::json;

#[test]
fn rotation_preserves_unlock_mode_until_explicitly_changed() {
    for mode in ["manual", "managed"] {
        let row = serde_json::from_value(json!({
            "id":"credential", "owner_id":"owner", "alias":"signing", "description":"",
            "purpose":"git_signing", "enabled":true, "generation":2, "status":"ready",
            "vm_count":0, "reused_by":[],
            "active":{"revision":1, "format_version":1, "algorithm":"ed25519",
                "fingerprint":"fixture", "unlock_mode":mode, "created_at":0, "public_material":[]}
        }))
        .unwrap();
        let mut draft = KeyDraft::new(Some(&row));
        draft.key = "cmVwbGFjZW1lbnQ=".into();
        draft.passphrase = "replacement-passphrase".into();
        assert_eq!(draft.payload().unwrap()["unlock_mode"], mode);
        draft.manual = false;
        assert_eq!(draft.payload().unwrap()["unlock_mode"], "managed");
        draft.manual = true;
        draft.source = "generate".into();
        assert_eq!(draft.payload().unwrap()["unlock_mode"], "managed");
    }
    assert!(!KeyDraft::new(None).manual);
}
