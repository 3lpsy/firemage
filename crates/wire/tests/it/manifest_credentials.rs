use firemage_wire::ManifestDocument;
use serde_json::{Value, json};

fn document() -> Value {
    json!({
        "version":1,
        "identities":[{"alias":"forge-key","purpose":"ssh_auth","fingerprint":"SHA256:expected"}],
        "server_trust":[{"input":{"alias":"forge","configuration":{"kind":"ssh","host":"git.example.test","port":22,"mode":"tofu"}},"fingerprints":[]}],
        "vms":[{"config":{"version":1,"vm":{"name":"agent"}}}],
        "identity_bindings":[{"vm":"agent","bindings":[{"identity_id":"forge-key","alias":"forge","purpose":"ssh_auth","ssh":{"trust_id":"forge","remote_users":["git"]}}]}]
    })
}
#[test]
fn manifest_bindings_preserve_default_strict_explicit_opt_out_and_empty_revocation() {
    for strict in [None, Some(false), Some(true)] {
        let mut value = document();
        if let Some(strict) = strict {
            value["identity_bindings"][0]["bindings"][0]["ssh"]["require_host_bound"] =
                json!(strict);
        }
        let parsed: ManifestDocument = serde_json::from_value(value).unwrap();
        parsed.validate(false).unwrap();
        assert_eq!(
            parsed.identity_bindings[0].bindings[0]
                .ssh
                .as_ref()
                .unwrap()
                .require_host_bound,
            strict.unwrap_or(true)
        );
        let encoded = serde_json::to_string(&parsed).unwrap();
        assert!(!encoded.contains("private_key"));
        assert!(!encoded.contains("passphrase"));
        let roundtrip: ManifestDocument = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            roundtrip.identity_bindings[0].bindings,
            parsed.identity_bindings[0].bindings
        );
    }
    let mut value = document();
    value["identity_bindings"][0]["bindings"] = json!([]);
    let parsed: ManifestDocument = serde_json::from_value(value).unwrap();
    parsed.validate(false).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap()["identity_bindings"][0]["bindings"],
        json!([])
    );
}
#[test]
fn manifest_rejects_unpinned_unknown_and_cross_purpose_references() {
    let edits: [fn(&mut Value); 6] = [
        |v| v["identities"][0]["fingerprint"] = json!(""),
        |v| v["identity_bindings"][0]["bindings"][0]["identity_id"] = json!("missing"),
        |v| v["identity_bindings"][0]["bindings"][0]["ssh"]["trust_id"] = json!("missing"),
        |v| v["identities"][0]["purpose"] = json!("git_signing"),
        |v| v["identity_bindings"][0]["vm"] = json!("missing"),
        |v| {
            v["server_trust"][0]["input"]["configuration"] =
                json!({"kind":"tls","roots_mode":"system_and_provided"})
        },
    ];
    for edit in edits {
        let mut value = document();
        edit(&mut value);
        let parsed: ManifestDocument = serde_json::from_value(value).unwrap();
        assert!(parsed.validate(false).is_err());
    }
}
