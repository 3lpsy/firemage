use crate::report::Report;
use std::process::Command;

#[test]
fn mount_benchmark_fixture_oracle_and_boundaries() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("python3")
        .arg("-B")
        .arg(root.join("scripts/bench/tests.py"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn standalone_bundle_contains_every_script_with_current_contents() {
    let directory = tempfile::tempdir().unwrap();
    crate::assets::unpack(directory.path()).unwrap();
    let source =
        script_inventory(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts"));
    let bundled = script_inventory(&directory.path().join("crates/tests-infra/scripts"));
    assert_eq!(
        source.keys().collect::<Vec<_>>(),
        bundled.keys().collect::<Vec<_>>(),
        "standalone runner fixture inventory differs from the scripts tree"
    );
    for (path, content) in source {
        assert!(
            bundled[&path] == content,
            "standalone runner fixture contents differ: {}",
            path.display()
        );
    }
}

fn script_inventory(
    root: &std::path::Path,
) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                if entry.file_name() != "__pycache__" {
                    directories.push(path);
                }
            } else {
                assert!(
                    kind.is_file(),
                    "unexpected fixture type: {}",
                    path.display()
                );
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(path).unwrap(),
                );
            }
        }
    }
    files
}

#[test]
fn failed_suite_retains_output_and_structured_failure() {
    let directory = tempfile::tempdir().unwrap();
    let mut report = Report::new(directory.path()).unwrap();
    let mut command = Command::new("sh");
    command.args(["-c", "echo guest-output; echo guest-error >&2; exit 7"]);
    assert!(report.run("fixture", &mut command).is_err());
    let result: serde_json::Value = serde_json::from_slice(
        &std::fs::read(directory.path().join("infra-results.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(result["status"], "failed");
    assert_eq!(result["checks"][0]["exit_code"], 7);
    assert_eq!(
        std::fs::read_to_string(directory.path().join("infra-fixture-stdout.log")).unwrap(),
        "guest-output\n"
    );
    assert_eq!(
        std::fs::read_to_string(directory.path().join("infra-fixture-stderr.log")).unwrap(),
        "guest-error\n"
    );
}

#[test]
fn fixture_disposal_retains_identity_on_failure_and_uses_production_cleanup() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("python3")
        .arg("-B")
        .arg(root.join("src/tests/cleanup.py"))
        .arg(root.join("scripts"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
