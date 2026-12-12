use super::*;
use serde_json::json;

#[test]
fn forms_preserve_identity_paths_and_unix_permissions() {
    let spec = json!({"attachments":[{"asset_id":"00000000-0000-0000-0000-000000000001", "destination":"/workspace/config.json", "uid":1000,"gid":1001,"mode":493}]});
    let forms = from_spec(&spec);
    assert_eq!(forms[0].mode, "0755");
    assert_eq!(
        serde_json::to_value(attachments(&forms).unwrap()).unwrap(),
        serde_json::to_value(
            serde_json::from_value::<Vec<firemage_wire::AssetAttachment>>(
                spec["attachments"].clone()
            )
            .unwrap()
        )
        .unwrap()
    );
}
#[test]
fn invalid_attachment_fields_never_silently_fall_back() {
    let mut form = AttachmentForm {
        asset_id: "00000000-0000-0000-0000-000000000001".into(),
        destination: "/workspace/config".into(),
        ..Default::default()
    };
    assert!(form.attachment().is_ok());
    form.mode = "0899".into();
    assert!(form.attachment().is_err());
    form.mode = "0644".into();
    form.uid = "-1".into();
    assert!(form.attachment().is_err());
    form.uid = "0".into();
    form.destination = "/workspace/../etc/config".into();
    assert!(form.attachment().is_err());
}

#[test]
fn secret_forms_roundtrip_names_without_becoming_public_asset_references() {
    let spec = json!({"secret_attachments":[{"secret":"credentials", "destination":"/root/.config/service/auth.json"}]});
    let forms = from_spec(&spec);
    assert!(attachments(&forms).unwrap().is_empty());
    assert_eq!(forms[0].mode, "0600");
    let secrets = secret_attachments(&forms).unwrap();
    assert_eq!(secrets[0].secret, "credentials");
    assert_eq!(secrets[0].mode, 0o600);
    let mut forms = forms;
    forms[0].destination = "/etc/../private".into();
    assert!(secret_attachments(&forms).is_err());
}

#[test]
fn attachment_policies_and_install_identity_survive_editing() {
    let spec = json!({"attachments":[{"attachment_id":"00000000-0000-0000-0000-000000000002",
        "asset_id":"00000000-0000-0000-0000-000000000001", "destination":"/workspace/repo",
        "refresh":"cached", "install":"once", "directory_mode":"overlay"}]});
    let forms = from_spec(&spec);
    let output = attachments(&forms).unwrap();
    assert_eq!(
        output[0].attachment_id.as_deref(),
        Some("00000000-0000-0000-0000-000000000002")
    );
    assert_eq!(output[0].install, firemage_wire::AssetInstallPolicy::Once);
    assert_eq!(
        output[0].directory_mode,
        firemage_wire::AssetDirectoryMode::Overlay
    );
    let mut conflicting = forms;
    conflicting[0].refresh = firemage_wire::AssetRefreshPolicy::OnStart;
    assert!(attachments(&conflicting).is_err());
}
