use crate::args::{Cli, Command, Resource};
use clap::Parser;

fn import(args: &[&str]) -> super::Command {
    let cli = Cli::try_parse_from([&["firemage", "asset", "import"], args].concat()).unwrap();
    let Command::Resource(Resource::Asset(command)) = cli.command else {
        panic!("expected asset import");
    };
    command
}

#[test]
fn import_takes_replace_like_the_other_create_verbs() {
    let pinned = import(&[
        "https://example.com/model.bin",
        "--alias",
        "model",
        "--filename",
        "model.bin",
        "--sha256",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "--replace",
    ]);
    let super::Command::Import {
        url,
        alias,
        sha256,
        replace,
        ..
    } = pinned
    else {
        panic!("expected asset import");
    };
    assert_eq!(
        (url.as_str(), alias.as_str()),
        ("https://example.com/model.bin", "model")
    );
    assert!(sha256.is_some() && replace);
    let plain = import(&["https://x/y", "--alias", "a", "--filename", "f"]);
    assert!(matches!(
        plain,
        super::Command::Import { replace: false, .. }
    ));
}

#[test]
fn git_cli_selects_one_ref_and_secret_reference_file() {
    let cli = Cli::try_parse_from([
        "firemage",
        "asset",
        "git",
        "https://git.example.test/repo.git",
        "--alias",
        "code",
        "--branch",
        "main",
        "--submodules",
        "--auth-file",
        "auth.toml",
    ])
    .unwrap();
    let Command::Resource(Resource::Asset(super::Command::Git(args))) = cli.command else {
        panic!("expected Git import");
    };
    assert_eq!(args.branch.as_deref(), Some("main"));
    assert!(args.submodules);
    assert_eq!(
        args.auth_file.unwrap(),
        std::path::PathBuf::from("auth.toml")
    );
    assert!(
        Cli::try_parse_from([
            "firemage",
            "asset",
            "git",
            "https://git.example.test/repo.git",
            "--alias",
            "code",
            "--branch",
            "main",
            "--tag",
            "v1"
        ])
        .is_err()
    );
    let refresh = Cli::try_parse_from(["firemage", "asset", "redownload", "code"]).unwrap();
    assert!(matches!(
        refresh.command,
        Command::Resource(Resource::Asset(super::Command::Refresh { .. }))
    ));
}

#[test]
fn auth_file_rejects_literal_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("auth.toml");
    std::fs::write(&file, "headers = { Authorization = \"do-not-accept\" }").unwrap();
    assert!(super::source::auth(Some(&file)).is_err());
    std::fs::write(
        &file,
        "headers = { Authorization = { secret = \"token\", prefix = \"Bearer \" } }",
    )
    .unwrap();
    assert_eq!(
        super::source::auth(Some(&file)).unwrap().secret_names(),
        ["token"]
    );
}
