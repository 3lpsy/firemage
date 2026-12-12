use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::KeyPair;

fn signed() -> (Vec<u8>, Vec<u8>, String) {
    let key = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[17; 32]).unwrap();
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version":1,"version":"1.2.3","artifacts":[{
            "component":"firemage","platform":"linux-x86_64",
            "name":"firemage-linux-v1.2.3-x86_64","size":10,"sha256":"a".repeat(64)
        }]
    }))
    .unwrap();
    let signature = key.sign(&bytes).as_ref().to_vec();
    (bytes, signature, STANDARD.encode(key.public_key().as_ref()))
}
#[test]
fn signature_authenticates_exact_bytes_and_key() {
    let (mut bytes, signature, key) = signed();
    assert!(
        verify(&bytes, &signature, &key)
            .unwrap()
            .is_newer_than("1.2.2")
            .unwrap()
    );
    assert!(
        !verify(&bytes, &signature, &key)
            .unwrap()
            .is_newer_than("1.2.3")
            .unwrap()
    );
    assert!(verify(&bytes, &signature, &STANDARD.encode([19; 32])).is_err());
    bytes.push(b' ');
    assert!(verify(&bytes, &signature, &key).is_err());
}
#[test]
fn rejects_invalid_claims_after_valid_signature() {
    let (bytes, _, _) = signed();
    let mut manifest: Manifest = serde_json::from_slice(&bytes).unwrap();
    manifest.artifacts.push(manifest.artifacts[0].clone());
    assert!(manifest.ensure_valid().is_err());
    manifest.artifacts.pop();
    manifest.artifacts[0].name = "../firemage".into();
    assert!(manifest.ensure_valid().is_err());
}
#[test]
fn templates_and_content_are_bounded() {
    assert!(artifact_url("https://example.test/{other}", "1.0.0", "x").is_err());
    assert!(ensure_https("http://example.test/update.json").is_err());
    assert!(ensure_https("https://user:password@example.test/update.json").is_err());
    assert_eq!(
        signature_url("https://example.test/latest/update.json")
            .unwrap()
            .as_str(),
        "https://example.test/latest/update.json.sig"
    );
    ensure_content(b"abc", 3, &digest(b"abc")).unwrap();
    assert!(ensure_content(b"abc", 4, &digest(b"abc")).is_err());
}

#[test]
fn baked_pem_and_raw_keys_share_the_same_fingerprint() {
    let key = public_key(DEFAULT_PUBLIC_KEY).unwrap();
    assert_eq!(
        fingerprint(DEFAULT_PUBLIC_KEY).unwrap(),
        fingerprint(&STANDARD.encode(key)).unwrap()
    );
    assert!(public_key(&DEFAULT_PUBLIC_KEY.replace("MCow", "MCsw")).is_err());
    assert!(public_key("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----").is_err());
}

#[test]
fn exact_selection_uses_only_the_managed_template_and_signed_version() {
    let template = "https://releases.example.test/v{version}/{artifact}";
    assert_eq!(
        release_manifest_url(template, "1.2.3").unwrap().as_str(),
        "https://releases.example.test/v1.2.3/update.json"
    );
    for version in ["../latest", "1.2.3?capability=x", "1.2.3-rc.1", "01.2.3"] {
        assert!(release_manifest_url(template, version).is_err());
    }
    assert!(
        release_manifest_url("https://releases.example.test/latest/{artifact}", "1.2.3").is_err()
    );
    let (bytes, signature, key) = signed();
    let manifest = verify(&bytes, &signature, &key).unwrap();
    manifest.ensure_version("1.2.3").unwrap();
    assert!(manifest.ensure_version("1.2.2").is_err());
    let mut corrupt = signature;
    corrupt[0] ^= 1;
    assert!(verify(&bytes, &corrupt, &key).is_err());
}
