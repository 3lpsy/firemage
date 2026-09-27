use crate::{Entry, Manifest, Output, RelPath, SecretEntry, Section, load, parse};

const EXAMPLE: &str = r#"
version = 1

[[kernels]]
name = "vmlinux-6.1"
alias = "linux"
file = "kernels/vmlinux"

[[assets]]
alias = "source"
filename = "source.tar.gz"
file = "inputs/source.tar.gz"

[[networks]]
name = "ci"
subnet = "10.77.1.0/29"
gateway = "10.77.1.1"
policy = { mode = "firemage-only" }

[[upstream_proxies]]
alias = "corp"
proxy = { url = "http://proxy.internal:3128", username = { secret = "proxy-user" }, password = { secret = "proxy-pass" } }

[[egress]]
alias = "github"
upstream_proxy = "corp"
[egress.policy]
http = { port = 3128, rules = [{ host = "api.github.com", port = 443, scheme = "https", methods = ["GET"] }] }

[[secrets]]
name = "proxy-user"
env = "CI_PROXY_USER"

[[secrets]]
name = "proxy-pass"
env = "CI_PROXY_PASS"

[[vms]]
file = "vms/build.toml"
outputs = [{ path = "firemage/output/result" }, { path = "build/report.xml", optional = true }]
[vms.overrides]
environment = { CI = "1" }

[[vms]]
outputs = [{ path = "firemage/output/result" }]
[vms.config]
version = 1
kernel_alias = "linux"
egress_policy_alias = "github"
[[vms.config.attachments]]
alias = "source"
destination = "/opt/source.tar.gz"
uid = 0
gid = 0
mode = 420
[vms.config.vm]
name = "test"
kind = "job"
rootfs = { kind = "oci", image = "docker.io/library/alpine:3", size_mib = 1024 }
workload = { command = ["/bin/sh", "-c", "echo 7 > /firemage/output/result"] }
network = { network = "ci", address = "10.77.1.2", mac = "02:00:00:00:00:02" }
"#;

const BUILD_VM: &str = r#"
version = 1
kernel_alias = "linux"
[vm]
name = "build"
kind = "job"
rootfs = { kind = "oci", image = "docker.io/library/alpine:3", size_mib = 1024 }
"#;

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("manifest.toml"), EXAMPLE).unwrap();
    for sub in ["kernels", "inputs", "vms"] {
        std::fs::create_dir(dir.path().join(sub)).unwrap();
    }
    std::fs::write(dir.path().join("kernels/vmlinux"), b"elf").unwrap();
    std::fs::write(dir.path().join("inputs/source.tar.gz"), b"tar").unwrap();
    std::fs::write(dir.path().join("vms/build.toml"), BUILD_VM).unwrap();
    dir
}

#[test]
fn example_loads_resolves_and_validates_with_env_warnings() {
    let dir = workspace();
    let loaded = load(&dir.path().join("manifest.toml")).unwrap();
    let resolved = loaded.resolve().unwrap();
    assert_eq!(resolved.vms.len(), 2);
    assert_eq!(resolved.vms[0].document.vm.name, "build");
    assert_eq!(
        resolved.vms[0].outputs[1],
        Output {
            path: "build/report.xml".into(),
            optional: true
        }
    );
    let warnings = resolved.validate().unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].contains("CI_PROXY_USER"));
}

#[test]
fn file_references_cannot_escape_the_manifest_directory() {
    let dir = workspace();
    for bad in ["/etc/passwd", "../x", "a/../../x", "vms/./build.toml/.."] {
        assert!(RelPath::new(bad).is_err(), "{bad}");
    }
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("vms/link.toml")).unwrap();
    assert!(
        RelPath::new("vms/link.toml")
            .unwrap()
            .resolve(dir.path())
            .is_err()
    );
    assert!(
        RelPath::new("vms/missing.toml")
            .unwrap()
            .resolve(dir.path())
            .is_err()
    );
    assert!(
        RelPath::new("vms").unwrap().resolve(dir.path()).is_err(),
        "directories are not files"
    );
    RelPath::new("vms/build.toml")
        .unwrap()
        .resolve(dir.path())
        .unwrap();
}

#[test]
fn entries_take_exactly_one_source_and_report_inline_errors() {
    let dir = workspace();
    let check = |text: &str| -> String {
        std::fs::write(dir.path().join("m.toml"), text).unwrap();
        let error = load(&dir.path().join("m.toml"))
            .and_then(|l| l.resolve())
            .and_then(|r| r.validate())
            .unwrap_err();
        format!("{error:#}")
    };
    assert!(check("[[secrets]]\nname = \"s\"\nenv = \"A\"\n").contains("manifest version 0"));
    assert!(check("version = 2\n").contains("manifest version 2"));
    assert!(
        check("version = 1\n[[kernels]]\nname = \"k\"\nalias = \"a\"\n")
            .contains("exactly one of file or url")
    );
    assert!(check("version = 1\n[[kernels]]\nname = \"k\"\nalias = \"a\"\nfile = \"kernels/vmlinux\"\nurl = \"https://x/y\"\n").contains("exactly one"));
    assert!(
        check("version = 1\n[[assets]]\nalias = \"a\"\nfilename = \"f\"\nurl = \"http://x/y\"\n")
            .contains("https")
    );
    assert!(
        check("version = 1\n[[secrets]]\nname = \"s\"\nenv = \"9BAD\"\n")
            .contains("environment variable name")
    );
    assert!(check("version = 1\n[[secrets]]\nname = \"s\"\nenv = \"A\"\n[[secrets]]\nname = \"s\"\nenv = \"B\"\n").contains("duplicate secret name"));
    // An inline network with a typo reports the field error, not an opaque untagged failure.
    let error = check(
        "version = 1\n[[networks]]\nname = \"n\"\nsubnett = \"10.0.0.0/29\"\ngateway = \"10.0.0.1\"\n",
    );
    assert!(
        error.contains("subnett") || error.contains("unknown field"),
        "{error}"
    );
    assert!(
        check("version = 1\n[[vms]]\nfile = \"vms/build.toml\"\n").contains("unknown kernel alias")
    );
    assert!(check("version = 1\n[[vms]]\noutputs = [{ path = \"../etc\" }]\n[vms.config]\nversion = 1\n[vms.config.vm]\nname = \"v\"\n").contains("guest path"));
    assert!(check("version = 1\n[[vms]]\n[vms.overrides]\nvcpus = 2\n[vms.config]\nversion = 1\n[vms.config.vm]\nname = \"v\"\n").contains("require kind"));
    assert!(check("version = 1\n[[vms]]\n[vms.config]\nversion = 1\n[vms.config.vm]\nname = \"v\"\nenvironment = { K = { secret = \"nope\" } }\n").contains("not declared"));
    assert!(check("version = 1\n[[egress]]\nalias = \"e\"\nupstream_proxy = \"missing\"\n[egress.policy]\n").contains("unknown upstream proxy"));
}

#[test]
fn edits_round_trip_to_identical_toml() {
    let mut manifest = parse(EXAMPLE).unwrap();
    let before = manifest.to_toml().unwrap();
    assert_eq!(parse(&before).unwrap().to_toml().unwrap(), before);
    manifest
        .add_secret(SecretEntry {
            name: "token".into(),
            env: "CI_TOKEN".into(),
        })
        .unwrap();
    assert!(
        manifest
            .add_secret(SecretEntry {
                name: "token".into(),
                env: "X".into()
            })
            .is_err()
    );
    manifest
        .add_network(Entry::File {
            file: RelPath::new("networks/lan.toml").unwrap(),
        })
        .unwrap();
    assert_ne!(manifest.to_toml().unwrap(), before);
    manifest.remove(Section::Secrets, "token").unwrap();
    manifest
        .remove(Section::Networks, "networks/lan.toml")
        .unwrap();
    assert!(manifest.remove(Section::Vms, "nope").is_err());
    assert_eq!(manifest.to_toml().unwrap(), before);
    manifest.remove(Section::Vms, "test").unwrap();
    manifest.remove(Section::Vms, "vms/build.toml").unwrap();
    assert!(manifest.vms.is_empty());
    assert_eq!(
        "upstream-proxy".parse::<Section>().unwrap(),
        Section::UpstreamProxies
    );
    assert!(
        Manifest::new()
            .to_toml()
            .unwrap()
            .starts_with("version = 1")
    );
}

#[test]
fn environment_references_interpolate_and_userdata_comes_from_a_file() {
    // Not thread safe with other env-reading tests: names are unique to this test.
    unsafe {
        std::env::set_var("FM_TEST_IMAGE", "registry.example/agent:1");
        std::env::set_var("FM_TEST_MODEL", "qwen");
    }
    let dir = workspace();
    std::fs::write(
        dir.path().join("userdata.sh"),
        "#!/bin/sh\nMODEL='${FM_TEST_MODEL}'\necho \"$${FM_TEST_MODEL}\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("manifest.toml"),
        r#"
version = 1
[[vms]]
userdata_file = "userdata.sh"
[vms.config]
version = 1
kernel_alias = "linux"
[vms.config.vm]
name = "agent"
kind = "job"
rootfs = { kind = "oci", image = "${FM_TEST_IMAGE}", size_mib = 1024 }
"#,
    )
    .unwrap();
    let resolved = load(&dir.path().join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let vm = &resolved.vms[0];
    assert!(
        matches!(&vm.document.vm.rootfs, Some(firemage_wire::Asset::Oci { image, .. }) if image == "registry.example/agent:1")
    );
    assert_eq!(
        vm.overrides.as_ref().unwrap().userdata.as_deref(),
        Some("#!/bin/sh\nMODEL='qwen'\necho \"${FM_TEST_MODEL}\"\n")
    );
    assert_eq!(
        crate::interpolate("a$$${FM_TEST_MODEL}b $$ $x").unwrap(),
        "a$qwenb $ $x"
    );
    let unset = parse("version = 1\n[[networks]]\nname = \"${FM_TEST_UNSET}\"\n").unwrap_err();
    assert!(unset.to_string().contains("FM_TEST_UNSET"), "{unset}");
    assert!(parse("version = 1\n[[networks]]\nname = \"${\"\n").is_err());
}

#[test]
fn plans_rewrite_file_entries_to_references_and_list_their_uploads() {
    let dir = workspace();
    let resolved = load(&dir.path().join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let plan = resolved.plan().unwrap();
    let doc = &plan.document;
    assert!(doc.kernels[0].is_reference() && doc.assets[0].is_reference());
    assert_eq!(doc.assets[0].filename.as_deref(), Some("source.tar.gz"));
    assert_eq!(doc.secrets, ["proxy-user", "proxy-pass"]);
    assert_eq!(doc.vms.len(), 2);
    assert_eq!(doc.vms[0].config.vm.name, "build");
    assert_eq!(doc.vms[0].outputs, resolved.vms[0].outputs);
    assert!(doc.vms[0].overrides.is_some());
    assert_eq!(
        plan.uploads,
        [
            crate::Upload::Kernel {
                name: "vmlinux-6.1".into(),
                alias: "linux".into(),
                path: std::fs::canonicalize(dir.path().join("kernels/vmlinux")).unwrap(),
            },
            crate::Upload::Asset {
                alias: "source".into(),
                filename: "source.tar.gz".into(),
                path: std::fs::canonicalize(dir.path().join("inputs/source.tar.gz")).unwrap(),
            },
        ]
    );
    // The posted form carries no file keys and validates without local disks.
    let json = serde_json::to_string(doc).unwrap();
    assert!(!json.contains("\"file\""));
    doc.validate(false).unwrap();
    // A missing upload source fails the plan, not the pure document.
    std::fs::remove_file(dir.path().join("kernels/vmlinux")).unwrap();
    assert!(resolved.plan().is_err());
    assert_eq!(resolved.document().kernels.len(), 1);
}
