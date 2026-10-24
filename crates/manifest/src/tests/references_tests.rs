use crate::{load, parse_raw};

const MANIFEST: &str = r#"
version = 1
networks = [{ file = "networks/lan.toml" }]
egress = [{ file = "egress.toml" }]
[[kernels]]
name = "k"
alias = "linux"
url = "https://kernels.example.com/k"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
[[vms]]
file = "vms/agent.toml"
"#;

fn write(dir: &std::path::Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn resolve(dir: &std::path::Path) -> anyhow::Result<crate::Resolved> {
    load(&dir.join("manifest.toml"))?.resolve()
}

// Names are unique to this module: tests share the process environment.
#[test]
fn referenced_documents_interpolate_like_the_manifest() {
    unsafe {
        std::env::set_var("FM_REF_NET", "lan");
        std::env::set_var("FM_REF_HOST", "deps.example.com");
        std::env::set_var("FM_REF_IMAGE", "registry.example/agent:2");
        std::env::set_var("FM_REF_INJECT", "x\"\nkind = \"persistent");
    }
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("manifest.toml", MANIFEST),
            (
                "networks/lan.toml",
                "# ${FM_REF_NET}\nname = \"${FM_REF_NET}\"\nsubnet = \"10.77.3.0/29\"\ngateway = \"10.77.3.1\"\npolicy = { mode = \"firemage-only\" }\n",
            ),
            (
                "egress.toml",
                "alias = \"deps\"\n[[policy.http.rules]]\nhost = \"${FM_REF_HOST}\"\nheaders = { X-Note = \"a$${b}\" }\n",
            ),
            (
                "vms/agent.toml",
                r#"version = 1
kernel_alias = "linux"
egress_policy_alias = "deps"
[vm]
name = "agent"
kind = "job"
rootfs = { kind = "oci", image = "${FM_REF_IMAGE}", size_mib = 1024 }
workload = { command = ["/bin/sh", "-c", "echo $${HOME} $$$$ ${FM_REF_INJECT}"] }
network = { network = "lan", address = "10.77.3.2", mac = "02:00:00:00:03:02" }
"#,
            ),
        ],
    );
    let resolved = resolve(dir.path()).unwrap();
    assert_eq!(resolved.networks[0].name, "lan");
    let rule = &resolved.egress[0].policy.http.as_ref().unwrap().rules[0];
    assert_eq!(rule.host, "deps.example.com");
    assert_eq!(
        rule.headers["X-Note"],
        firemage_wire::ValueSource::Literal("a${b}".into())
    );
    let vm = &resolved.vms[0].document.vm;
    assert!(
        matches!(&vm.rootfs, Some(firemage_wire::Asset::Oci { image, .. }) if image == "registry.example/agent:2")
    );
    // The injected quote and newline stay inside the string; the job kind is unchanged.
    let command = vm.workload.as_ref().unwrap().command.as_ref().unwrap();
    assert_eq!(command[2], "echo ${HOME} $$ x\"\nkind = \"persistent");
    assert_eq!(vm.kind, Some(firemage_wire::VmKind::Job));
    resolved.validate().unwrap();
}

#[test]
fn an_unset_variable_names_the_referencing_file() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            (
                "manifest.toml",
                "version = 1\nnetworks = [{ file = \"networks/lan.toml\" }]\n",
            ),
            ("networks/lan.toml", "name = \"lan\"\n# ${FM_REF_UNSET}\n"),
        ],
    );
    let error = format!("{:#}", resolve(dir.path()).unwrap_err());
    assert!(
        error.contains("networks/lan.toml")
            && error.contains("unset environment variable FM_REF_UNSET"),
        "{error}"
    );
}

#[test]
fn raw_parse_keeps_templates_and_refuses_bare_ones() {
    let text = "version = 1\n\n[[networks]]\nname = \"${FM_REF_RAW}\"\nsubnet = \"10.77.4.0/29\"\ngateway = \"10.77.4.1\"\n\n[networks.policy]\nmode = \"firemage-only\"\n";
    let raw = parse_raw(text).unwrap();
    let written = raw.to_toml().unwrap();
    assert!(written.contains("name = \"${FM_REF_RAW}\""), "{written}");
    assert_eq!(parse_raw(&written).unwrap().to_toml().unwrap(), written);
    let dollars = parse_raw("version = 1\n[[secrets]]\nname = \"$$x\"\nenv = \"A\"\n").unwrap();
    assert!(dollars.to_toml().unwrap().contains("name = \"$$x\""));
    let bare = parse_raw("version = ${FM_REF_RAW}\n").unwrap_err();
    assert!(bare.to_string().contains("edit it by hand"), "{bare}");
}
