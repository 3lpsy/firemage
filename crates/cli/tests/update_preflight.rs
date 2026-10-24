//! The update preflight validates a staged configuration and names a refusal on stderr.
use std::{io::Write, process::Command, process::Stdio};

fn preflight(directory: &std::path::Path, grant: &str) -> (Option<i32>, String) {
    let data = directory.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let data = std::fs::canonicalize(data).unwrap();
    let staged = directory.join("staged.toml");
    std::fs::write(
        &staged,
        format!(
            "[server]\ndata_dir = {:?}\n\n[[server.outbound_dns_delegations]]\n{grant}\nhosts = [\"git.example.com\"]\n",
            data.to_str().unwrap()
        ),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_firemage"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("FIREMAGE_") {
            command.env_remove(name);
        }
    }
    let mut child = command
        .env("XDG_CONFIG_HOME", directory)
        .arg("--internal-update-preflight")
        .arg("--config")
        .arg(&staged)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = serde_json::json!({"config": {"data_dir": data}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn staged_name_grants_pass_and_refusals_print_one_fixed_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let named = "owner_username = \"admin\"\nproxy_alias = \"gateway\"";
    assert_eq!(preflight(path, named), (Some(0), String::new()));
    let mixed = "owner = \"0000000a-0000-4000-8000-000000000001\"\nowner_username = \"admin\"\nproxy_alias = \"gateway\"";
    assert_eq!(
        preflight(path, mixed),
        (Some(1), "invalid configuration TOML\n".into())
    );
    let (code, stderr) = preflight(
        path,
        "owner_username = \"bad name\"\nproxy_alias = \"gateway\"",
    );
    assert_eq!(code, Some(1));
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.starts_with("grant owner_username:"), "{stderr}");
}
