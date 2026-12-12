use super::overlay::baseline_manifest;

const FEATURES: &str = "[features]\nbenchmark-faults = [\"firemage-mount-sync/benchmark-faults\", \"firemage-mount-fs/benchmark-faults\", \"firemage-mount-protocol/benchmark-faults\"]\n";

fn manifest(features: &str) -> String {
    format!(
        "[package]\nname = \"firemage-mount-bench\"\nversion = \"0.1.0\"\n\n{features}\n[dependencies]\nlibc = \"0.2\"\n"
    )
}

#[test]
fn baseline_manifest_drops_only_the_fault_feature() {
    let variant = baseline_manifest(&manifest(FEATURES)).unwrap();
    assert!(!variant.contains("[features]"));
    assert!(variant.contains("[dependencies]\nlibc = \"0.2\""));
    assert!(variant.contains("version = \"0.1.0\""));
}

#[test]
fn baseline_manifest_refuses_other_features() {
    let widened = FEATURES.replace("\"]\n", "\", \"extra/x\"]\n");
    assert!(baseline_manifest(&manifest(&widened)).is_err());
    assert!(baseline_manifest(&manifest("")).is_err());
}

#[test]
fn the_real_driver_manifest_has_an_approved_variant() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/mount-bench/Cargo.toml"
    ))
    .unwrap();
    let variant = baseline_manifest(&text).unwrap();
    assert!(!variant.contains("benchmark-faults"));
}
