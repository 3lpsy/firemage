use crate::*;

#[test]
fn omitted_ssh_mode_is_strict_and_explicit_opt_out_round_trips() {
    let json = r#"{"identity_id":"11111111-1111-4111-8111-111111111111","alias":"forge","purpose":"ssh_auth","ssh":{"remote_users":["git"],"trust_id":"22222222-2222-4222-8222-222222222222"}}"#;
    let mut binding: IdentityBindingInput = serde_json::from_str(json).unwrap();
    binding.validate().unwrap();
    assert!(binding.ssh.as_ref().unwrap().require_host_bound);
    binding.ssh.as_mut().unwrap().require_host_bound = false;
    let again: IdentityBindingInput =
        serde_json::from_str(&serde_json::to_string(&binding).unwrap()).unwrap();
    assert!(!again.ssh.unwrap().require_host_bound);
}
#[test]
fn signing_and_tls_bindings_reject_ssh_auth_constraints() {
    let json = r#"{"identity_id":"11111111-1111-4111-8111-111111111111","alias":"sign","purpose":"git_signing","ssh":{"remote_users":["git"],"trust_id":"22222222-2222-4222-8222-222222222222"}}"#;
    let binding: IdentityBindingInput = serde_json::from_str(json).unwrap();
    assert!(binding.validate().is_err());
}
#[test]
fn binding_alias_cannot_replace_shared_configuration() {
    ensure_identity_alias("config").unwrap();
    let mut binding: IdentityBindingInput = serde_json::from_value(serde_json::json!({
        "identity_id":"11111111-1111-4111-8111-111111111111",
        "alias":"config", "purpose":"git_signing"
    }))
    .unwrap();
    assert!(
        binding
            .validate()
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
    binding.alias = "git-config".into();
    binding.validate().unwrap();
}
#[test]
fn import_debug_never_prints_key_or_password() {
    let input = IdentityImport {
        alias: "test".into(),
        description: String::new(),
        purpose: IdentityPurpose::SshAuth,
        unlock_mode: UnlockMode::Managed,
        source: IdentityImportSource::Upload {
            private_key_base64: "private-bytes".to_owned().into(),
        },
        passphrase: Some("top-secret".to_owned().into()),
        certificate_base64: None,
        certificate_asset_id: None,
    };
    let debug = format!("{input:?}");
    assert!(!debug.contains("private-bytes"));
    assert!(!debug.contains("top-secret"));
}
#[test]
fn trust_endpoints_cannot_be_wildcards_or_urls() {
    for host in [
        "*.example.com",
        "https://example.com",
        "example.com/path",
        "a\nb",
    ] {
        assert!(ensure_identity_endpoint(host, 22).is_err());
    }
    ensure_identity_endpoint("git.example.com", 2222).unwrap();
    assert!(ensure_identity_endpoint("git.example.com", 0).is_err());
}

mod alias;
