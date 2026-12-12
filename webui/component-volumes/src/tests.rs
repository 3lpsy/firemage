use crate::*;
use serde_json::json;
fn spec() -> serde_json::Value {
    json!({"name":"cached","kind":"persistent","web_terminal":{},"volumes":[
        {"name":"cache","size_mib":131072,"guest_path":"/var/cache"},
        {"name":"models","size_mib":64,"guest_path":"/models"}
    ]})
}
fn error(forms: &[VolumeForm]) -> String {
    volumes(forms).unwrap_err()
}
#[test]
fn volumes_survive_json_and_toml() {
    let original = spec();
    let mut value = original.clone();
    apply(&mut value, &from_spec(&original)).unwrap();
    assert_eq!(value, original);
    assert_eq!(summary(&from_spec(&value)), "2 volumes");
    let typed: firemage_wire::VmSpec = serde_json::from_value(value).unwrap();
    typed.validate().unwrap();
    let restored: firemage_wire::VmSpec =
        toml::from_str(&toml::to_string(&typed).unwrap()).unwrap();
    assert_eq!(restored.volumes, typed.volumes);
}
#[test]
fn rows_parse_mib_and_apply_the_server_rules() {
    let mut forms = from_spec(&spec());
    forms[1].size_mib = "64M".into();
    assert_eq!(
        error(&forms),
        "Volume 2: Size must be a whole number of MiB"
    );
    for (size, valid) in [
        ("63", false),
        ("2097153", false),
        ("2097152", true),
        ("64", true),
    ] {
        forms[1].size_mib = size.into();
        assert_eq!(volumes(&forms).is_ok(), valid, "{size}");
    }
    forms[1].name = "Models".into();
    assert!(error(&forms).starts_with("Volume 2: volume names"));
    forms[1].name = "models".into();
    forms[1].guest_path = "/proc/models".into();
    assert!(error(&forms).starts_with("Volume 2: volume guest_path"));
    forms[1].guest_path = "/var/cache/models".into();
    assert!(error(&forms).contains("must not nest"));
}
#[test]
fn removing_every_row_drops_volumes_and_keeps_other_fields() {
    let mut value = spec();
    apply(&mut value, &[]).unwrap();
    assert!(value.get("volumes").is_none());
    assert_eq!(value["web_terminal"], json!({}));
}
#[test]
fn only_the_row_that_loaded_a_disk_is_locked() {
    let mut forms = from_spec(&spec());
    forms.push(VolumeForm {
        name: "cache".into(),
        guest_path: "/scratch".into(),
        ..VolumeForm::default()
    });
    let disks = ["cache".to_owned()];
    let locks: Vec<_> = forms.iter().map(|form| form.is_locked(&disks)).collect();
    assert_eq!(locks, [true, false, false]);
    assert!(error(&forms).contains("must be unique"));
}
