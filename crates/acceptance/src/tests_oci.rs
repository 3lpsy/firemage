use crate::servers::OciRegistry;
use flate2::{Compression, write::GzEncoder};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Write;

fn gzipped_tar(entries: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, body) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, path, *body).unwrap();
    }
    let tar_bytes = builder.into_inner().unwrap();
    let diff_id = format!("sha256:{:x}", Sha256::digest(&tar_bytes));
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&tar_bytes).unwrap();
    (encoder.finish().unwrap(), diff_id)
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[test]
fn oci_registry_serves_v2_manifest_config_and_layer_with_exact_digests() {
    let payload = vec![b'a'; 256 * 1024];
    let (layer_gz, expected_diff_id) =
        gzipped_tar(&[("etc/release", b"alpine-fixture\n"), ("var/blob", &payload)]);
    let expected_layer_digest = sha256(&layer_gz);
    let registry = OciRegistry::start("library/alpine", "3", layer_gz.clone()).unwrap();
    let (manifest_digest, config_digest, layer_digest, diff_id) = registry.digests();
    assert_eq!(diff_id, expected_diff_id);
    assert_eq!(layer_digest, expected_layer_digest);
    assert!(registry.reference().ends_with("/library/alpine:3"));

    let root = reqwest::Certificate::from_pem(registry.ca_pem().as_bytes()).unwrap();
    let client = reqwest::blocking::Client::builder()
        .add_root_certificate(root)
        .no_proxy()
        .build()
        .unwrap();
    let base = format!("https://127.0.0.1:{}", registry.port());

    let ping = client.get(format!("{base}/v2/")).send().unwrap();
    assert_eq!(ping.status(), 200);
    assert_eq!(
        ping.headers()
            .get("docker-distribution-api-version")
            .and_then(|v| v.to_str().ok()),
        Some("registry/2.0")
    );

    let head = client
        .head(format!("{base}/v2/library/alpine/manifests/3"))
        .send()
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(
        head.headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok()),
        Some(manifest_digest)
    );
    assert!(head.bytes().unwrap().is_empty());

    let manifest_response = client
        .get(format!("{base}/v2/library/alpine/manifests/3"))
        .send()
        .unwrap();
    assert_eq!(manifest_response.status(), 200);
    assert_eq!(
        manifest_response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/vnd.oci.image.manifest.v1+json")
    );
    assert_eq!(
        manifest_response
            .headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok()),
        Some(manifest_digest)
    );
    let manifest_bytes = manifest_response.bytes().unwrap();
    assert_eq!(sha256(&manifest_bytes), manifest_digest);
    let manifest: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest["schemaVersion"], 2);
    assert_eq!(manifest["config"]["digest"], config_digest);
    assert_eq!(manifest["layers"][0]["digest"], expected_layer_digest);
    assert_eq!(manifest["layers"][0]["size"], layer_gz.len());

    let by_digest = client
        .get(format!(
            "{base}/v2/library/alpine/manifests/{manifest_digest}"
        ))
        .send()
        .unwrap();
    assert_eq!(by_digest.status(), 200);
    assert_eq!(by_digest.bytes().unwrap().as_ref(), manifest_bytes.as_ref());

    let config_response = client
        .get(format!("{base}/v2/library/alpine/blobs/{config_digest}"))
        .send()
        .unwrap();
    assert_eq!(config_response.status(), 200);
    assert_eq!(
        config_response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/vnd.oci.image.config.v1+json")
    );
    let config_bytes = config_response.bytes().unwrap();
    assert_eq!(sha256(&config_bytes), config_digest);
    let config: Value = serde_json::from_slice(&config_bytes).unwrap();
    assert_eq!(config["os"], "linux");
    assert_eq!(config["rootfs"]["type"], "layers");
    assert_eq!(config["rootfs"]["diff_ids"][0], expected_diff_id);

    let layer_response = client
        .get(format!("{base}/v2/library/alpine/blobs/{layer_digest}"))
        .send()
        .unwrap();
    assert_eq!(layer_response.status(), 200);
    assert_eq!(
        layer_response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/vnd.oci.image.layer.v1.tar+gzip")
    );
    let layer_bytes = layer_response.bytes().unwrap();
    assert_eq!(layer_bytes.as_ref(), layer_gz.as_slice());
    assert_eq!(sha256(&layer_bytes), expected_layer_digest);

    let missing = client
        .get(format!("{base}/v2/library/alpine/blobs/sha256:missing"))
        .send()
        .unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(registry.requests().unwrap().len(), 7);
}

#[test]
fn oci_boot_markers_ignore_partial_lines_and_parse_sizes() {
    let partial = "booting...\nOCI_BOOT_ONE:12345\n";
    assert_eq!(crate::cases::parse_boot_one(partial), None);
    let complete = "booting...\nOCI_BOOT_ONE:120320:END\r\n";
    assert_eq!(crate::cases::parse_boot_one(complete), Some(120_320));

    let partial_two = "OCI_BOOT_TWO:370000:sentinel-v1\n";
    assert_eq!(crate::cases::parse_boot_two(partial_two), None);
    let complete_two = "OCI_BOOT_ONE:120320:END\nOCI_BOOT_TWO:370112:sentinel-v1:END\r\n";
    assert_eq!(
        crate::cases::parse_boot_two(complete_two),
        Some((370_112, "sentinel-v1".into()))
    );
}

#[test]
fn oci_manifest_renders_valid_toml_with_volume_and_registry_ca() {
    let text = crate::cases::manifest_toml("127.0.0.1:5000/library/alpine:3", 384).unwrap();
    let parsed: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(parsed["version"].as_integer(), Some(1));
    assert_eq!(parsed["kernels"][0]["alias"].as_str(), Some("linux"));
    assert_eq!(parsed["secrets"][0]["name"].as_str(), Some("registry-ca"));
    let vm = &parsed["vms"][0]["config"]["vm"];
    assert_eq!(vm["rootfs"]["kind"].as_str(), Some("oci"));
    assert_eq!(vm["rootfs"]["size_mib"].as_integer(), Some(384));
    assert_eq!(
        vm["rootfs"]["registry"]["ca_secret"].as_str(),
        Some("registry-ca")
    );
    assert_eq!(vm["volumes"][0]["name"].as_str(), Some("data"));
    assert_eq!(vm["volumes"][0]["guest_path"].as_str(), Some("/data"));
    assert!(!text.contains("${"));
}
