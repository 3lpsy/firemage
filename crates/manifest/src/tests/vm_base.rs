#![allow(unsafe_code)]
use crate::{Section, load, parse};

const BASE: &str = r#"
# Shared by every agent VM.
version = 1
kernel_alias = "linux"
mounts = [{ name = "project", guest_path = "/mnt/project", direction = "bidirectional" }]
[vm]
kind = "persistent"
vcpus = 4
memory_mib = 16384
rootfs = { kind = "oci", image = "${FM_BASE_IMAGE}", size_mib = 4096 }
workload = { command = ["/usr/local/bin/agent-init"] }
network = { network = "lan" }
environment = { SHARED = "1", PROJECT = "" }
"#;

const MANIFEST: &str = r#"
version = 1
[[vms]]
base = "common/agent-vm.toml"
[vms.config.vm]
name = "agent-one"
memory_mib = 8192
network.address = "10.77.5.2"
network.mac = "02:00:00:00:05:02"
environment.PROJECT = "one"
[vms.append]
mounts = [{ name = "home-one", guest_path = "/home/agent", direction = "bidirectional" }]

[[vms]]
base = "common/agent-vm.toml"
[vms.config.vm]
name = "agent-two"
workload.command = ["/bin/other"]
network = { address = "10.77.5.3", mac = "02:00:00:00:05:03" }
"#;

/// What the first entry spells out by hand.
const AGENT_ONE: &str = r#"
version = 1
kernel_alias = "linux"
mounts = [
  { name = "project", guest_path = "/mnt/project", direction = "bidirectional" },
  { name = "home-one", guest_path = "/home/agent", direction = "bidirectional" },
]
[vm]
name = "agent-one"
kind = "persistent"
vcpus = 4
memory_mib = 8192
rootfs = { kind = "oci", image = "registry.example/agent:3", size_mib = 4096 }
workload = { command = ["/usr/local/bin/agent-init"] }
network = { network = "lan", address = "10.77.5.2", mac = "02:00:00:00:05:02" }
environment = { SHARED = "1", PROJECT = "one" }
"#;

fn workspace(manifest: &str, base: &str) -> tempfile::TempDir {
    unsafe { std::env::set_var("FM_BASE_IMAGE", "registry.example/agent:3") };
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("common")).unwrap();
    std::fs::write(dir.path().join("manifest.toml"), manifest).unwrap();
    std::fs::write(dir.path().join("common/agent-vm.toml"), base).unwrap();
    dir
}

fn resolve(dir: &tempfile::TempDir) -> anyhow::Result<crate::Resolved> {
    load(&dir.path().join("manifest.toml"))?.resolve()
}

fn error(manifest: &str, base: &str) -> String {
    format!("{:#}", resolve(&workspace(manifest, base)).unwrap_err())
}

fn json(document: &firemage_wire::VmConfigDocument) -> serde_json::Value {
    serde_json::to_value(document).unwrap()
}

#[test]
fn config_merges_over_the_base_and_append_extends_its_arrays() {
    let dir = workspace(MANIFEST, BASE);
    let resolved = resolve(&dir).unwrap();
    let expected: firemage_wire::VmConfigDocument = toml::from_str(AGENT_ONE).unwrap();
    assert_eq!(json(&resolved.vms[0].document), json(&expected));
    // An array in config replaces the base array; without append the base mounts stay.
    let two = &resolved.vms[1].document;
    let command = two.vm.workload.as_ref().unwrap().command.as_ref().unwrap();
    assert_eq!(command, &["/bin/other"]);
    assert_eq!(two.mounts.len(), 1);
    assert_eq!(two.vm.memory_mib, 16384);
    assert_eq!(two.vm.environment.len(), 2);
    // `validate --print` shows the merged documents and reads back as the same document.
    let printed = resolved.document_toml().unwrap();
    assert!(printed.contains("memory_mib = 8192"), "{printed}");
    let document: firemage_wire::ManifestDocument = toml::from_str(&printed).unwrap();
    assert_eq!(json(&document.vms[0].config), json(&expected));
}

#[test]
fn base_entries_round_trip_and_are_keyed_by_name() {
    let mut manifest = parse(MANIFEST).unwrap();
    let written = manifest.to_toml().unwrap();
    assert!(
        written.contains("base = \"common/agent-vm.toml\""),
        "{written}"
    );
    let dir = workspace(&written, BASE);
    let again = resolve(&dir).unwrap();
    let first = resolve(&workspace(MANIFEST, BASE)).unwrap();
    assert_eq!(json(&again.vms[0].document), json(&first.vms[0].document));
    assert!(manifest.add_vm(manifest.vms[0].clone()).is_err());
    manifest.remove(Section::Vms, "agent-one").unwrap();
    assert_eq!(manifest.vms[0].key(), Some("agent-two"));
}

#[test]
fn malformed_base_entries_name_the_entry_or_vm() {
    let entry = |body: &str| format!("version = 1\n[[vms]]\n{body}");
    let cases = [
        (
            entry(
                "base = \"common/agent-vm.toml\"\nfile = \"common/agent-vm.toml\"\n[vms.config.vm]\nname = \"x\"\n",
            ),
            BASE,
            "VM entry 1: base and file are exclusive",
        ),
        (
            entry("base = \"common/agent-vm.toml\"\n[vms.config.vm]\nmemory_mib = 1\n"),
            BASE,
            "VM entry 1: base needs config.vm.name",
        ),
        (
            entry("file = \"common/agent-vm.toml\"\n[vms.append]\nmounts = []\n"),
            BASE,
            "VM entry 1: append needs base",
        ),
        (
            entry(
                "base = \"common/agent-vm.toml\"\n[vms.config.vm]\nname = \"x\"\n[vms.append.vm]\nmemory_mib = 1\n",
            ),
            BASE,
            "VM x (base common/agent-vm.toml): append.vm.memory_mib is not an array",
        ),
        (
            entry(
                "base = \"common/agent-vm.toml\"\n[vms.config.vm]\nname = \"x\"\nmemroy_mib = 1\n",
            ),
            BASE,
            "VM x (base common/agent-vm.toml): unknown field `memroy_mib`",
        ),
        (
            entry("base = \"common/agent-vm.toml\"\n[vms.config.vm]\nname = \"x\"\n"),
            "base = \"other.toml\"\nversion = 1\n[vm]\nname = \"y\"\n",
            "unknown field `base`",
        ),
    ];
    for (manifest, base, expected) in cases {
        let message = error(&manifest, base);
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

#[test]
fn inline_documents_without_base_keep_typed_positioned_errors() {
    let text = "version = 1\n[[vms]]\n[vms.config]\nversion = 1\n[vms.config.vm]\nname = \"v\"\nmemroy_mib = 1\n";
    let message = format!("{:#}", parse(text).unwrap_err());
    assert!(
        message.contains("line 7") && message.contains("memroy_mib"),
        "{message}"
    );
}

#[test]
fn ordered_policy_aliases_inherit_replace_and_append_after_legacy_normalization() {
    let base = "version=1\negress_policy_alias=\"first\"\n[vm]\nname=\"base\"\n";
    let manifest = |config: &str, append: &str| {
        format!(
            "version=1\n[[vms]]\nbase=\"common/agent-vm.toml\"\n[vms.config]\n{config}\n[vms.config.vm]\nname=\"child\"\n{append}"
        )
    };
    for (config, append, expected) in [
        ("", "", vec!["first"]),
        ("egress_policy_aliases=[\"second\"]", "", vec!["second"]),
        ("egress_policy_aliases=[]", "", vec![]),
        (
            "",
            "[vms.append]\negress_policy_aliases=[\"second\"]",
            vec!["first", "second"],
        ),
        ("egress_policy_alias=\"second\"", "", vec!["second"]),
    ] {
        let result = resolve(&workspace(&manifest(config, append), base)).unwrap();
        assert_eq!(
            &*result.vms[0].document.egress_policy_aliases,
            expected.as_slice()
        );
    }
    let result = resolve(&workspace(
        &manifest("", "[vms.append]\negress_policy_aliases=[\"first\"]"),
        base,
    ))
    .unwrap();
    assert!(
        result.vms[0]
            .document
            .ensure_portable(true)
            .unwrap_err()
            .to_string()
            .contains("duplicate")
    );
    assert!(
        resolve(&workspace(
            &manifest("egress_policy_alias=\"one\"\negress_policy_aliases=[]", ""),
            base
        ))
        .is_err()
    );
}
