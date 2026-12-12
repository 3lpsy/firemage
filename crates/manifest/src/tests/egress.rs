use crate::{PolicyEntry, PolicySource, load, parse, read_policy_file};
use serde_json::json;
use std::path::Path;

const DEFAULTS: &str = r#"
alias = "agents"
[policy.http]
allowed_ips = ["100.64.0.0/10"]
[[policy.http.rules]]
host = "deps.example.com"
[[policy.http.rules]]
host = "db.example.com"
allowed_ips = ["10.0.0.0/8"]
[[policy.http.rules]]
host = "public.example.com"
allowed_ips = []
[[policy.http.rules]]
action = "deny"
host = "*.internal"
[[policy.http.rules]]
host = "*"
allowed_ips = []
[[policy.tunnels]]
name = "ssh"
listen_port = 2222
target_host = "git.example.com"
target_port = 22
"#;

const TEMPLATE: &str = r#"
alias = "forge"
[[policy.http.rules]]
host = "git.example.com"
scheme = "https"
clients = ["claude", "codex"]
headers = { Authorization = { secret = "forge-pat-{client}", prefix = "token " } }
"#;

const EXPLICIT: &str = r#"
alias = "forge"
[[policy.http.rules]]
host = "git.example.com"
scheme = "https"
clients = ["claude"]
headers = { Authorization = { secret = "forge-pat-claude", prefix = "token " } }
[[policy.http.rules]]
host = "git.example.com"
scheme = "https"
clients = ["codex"]
headers = { Authorization = { secret = "forge-pat-codex", prefix = "token " } }
"#;

fn pem(label: &str) -> String {
    format!("-----BEGIN CERTIFICATE-----\n{label}\n-----END CERTIFICATE-----\n")
}

fn read(dir: &Path, name: &str, text: &str) -> anyhow::Result<PolicyEntry> {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, text)?;
    read_policy_file(&path)
}

fn json_of(entry: &PolicyEntry) -> serde_json::Value {
    serde_json::to_value(&entry.policy).unwrap()
}

#[test]
fn the_http_default_fills_allow_rules_without_their_own_list() {
    let dir = tempfile::tempdir().unwrap();
    let policy = json_of(&read(dir.path(), "egress.toml", DEFAULTS).unwrap());
    let ips: Vec<_> = (0..5)
        .map(|index| policy["http"]["rules"][index]["allowed_ips"].clone())
        .collect();
    let tailnet = json!(["100.64.0.0/10"]);
    assert_eq!(
        ips,
        [
            tailnet,
            json!(["10.0.0.0/8"]),
            json!([]),
            json!([]),
            json!([])
        ]
    );
    assert_eq!(policy["tunnels"][0]["allowed_ips"], json!([]));
    assert!(policy["http"].get("allowed_ips").is_none());
    let wildcard = DEFAULTS.replace("host = \"*\"\nallowed_ips = []", "host = \"*\"");
    let error = format!("{:#}", read(dir.path(), "w.toml", &wildcard).unwrap_err());
    assert!(
        error.contains("rule 5: wildcard hosts need their own allowed_ips"),
        "{error}"
    );
    // `[]` pins nothing, so it is no default and a wildcard may omit its own list.
    let empty = wildcard.replace("allowed_ips = [\"100.64.0.0/10\"]", "allowed_ips = []");
    let policy = json_of(&read(dir.path(), "e.toml", &empty).unwrap());
    assert_eq!(policy["http"]["rules"][0]["allowed_ips"], json!([]));
    assert_eq!(policy["http"]["rules"][4]["allowed_ips"], json!([]));
}

#[test]
fn ca_files_resolve_beside_the_file_that_names_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("common")).unwrap();
    std::fs::write(root.join("ca.pem"), pem("root")).unwrap();
    std::fs::write(root.join("common/ca.pem"), pem("common")).unwrap();
    let policy = "[policy.http]\nupstream_ca_pem = { file = \"ca.pem\" }\n";
    std::fs::write(
        root.join("common/egress.toml"),
        format!("alias = \"shared\"\n{policy}"),
    )
    .unwrap();
    let manifest = format!(
        "version = 1\n[[egress]]\nfile = \"common/egress.toml\"\n[[egress]]\nalias = \"inline\"\n{}",
        policy.replace("[policy.http]", "[egress.policy.http]")
    );
    std::fs::write(root.join("manifest.toml"), manifest).unwrap();
    let resolved = load(&root.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let ca = |index: usize| {
        resolved.egress[index]
            .policy
            .http
            .as_ref()
            .unwrap()
            .upstream_ca_pem
            .clone()
    };
    assert_eq!(ca(0), Some(pem("common")));
    assert_eq!(ca(1), Some(pem("root")));
    resolved.validate().unwrap();
    // Escapes, links out of the directory and oversize files are refused.
    let named = |file: &str| {
        format!("alias = \"a\"\n[policy.http]\nupstream_ca_pem = {{ file = \"{file}\" }}\n")
    };
    std::os::unix::fs::symlink(root.join("ca.pem"), root.join("common/link.pem")).unwrap();
    std::fs::write(root.join("common/large.pem"), "x".repeat(65537)).unwrap();
    for (file, expected) in [
        ("../ca.pem", "without traversal"),
        ("link.pem", "must be a regular file inside"),
        ("large.pem", "larger than 65536 bytes"),
    ] {
        let error = format!(
            "{:#}",
            read(root, "common/bad.toml", &named(file)).unwrap_err()
        );
        assert!(error.contains(expected), "{file}: {error}");
    }
}

#[test]
fn templates_expand_to_the_explicit_form_and_must_be_declared() {
    let dir = tempfile::tempdir().unwrap();
    let expanded = read(dir.path(), "template.toml", TEMPLATE).unwrap();
    let explicit = read(dir.path(), "explicit.toml", EXPLICIT).unwrap();
    assert_eq!(expanded.policy, explicit.policy);
    let manifest = "version = 1\nsecrets = [{ name = \"forge-pat-claude\" }]\negress = [{ file = \"template.toml\" }]\n";
    std::fs::write(dir.path().join("manifest.toml"), manifest).unwrap();
    let resolved = load(&dir.path().join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let error = resolved.validate().unwrap_err().to_string();
    assert!(
        error.contains("secret \"forge-pat-codex\" is referenced but not declared"),
        "{error}"
    );
}

#[test]
fn stored_policies_read_back_unchanged_and_sources_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let stored = read(dir.path(), "explicit.toml", EXPLICIT).unwrap();
    let text = toml::to_string(&PolicySource::try_from(stored.clone()).unwrap()).unwrap();
    let again = read(dir.path(), "stored.toml", &text).unwrap();
    assert_eq!(again.policy, stored.policy);
    let manifest = parse(&format!(
        "version = 1\n{}",
        DEFAULTS
            .replace("alias", "[[egress]]\nalias")
            .replace("[policy", "[egress.policy")
    ))
    .unwrap();
    let written = manifest.to_toml().unwrap();
    assert!(
        written.contains("allowed_ips = [\"100.64.0.0/10\"]"),
        "{written}"
    );
    let reparsed = parse(&written).unwrap();
    assert_eq!(reparsed.egress.len(), 1);
}
