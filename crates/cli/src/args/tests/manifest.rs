use crate::args::{Cli, Command};
use clap::Parser;

#[test]
fn apply_is_the_only_manifest_verb_that_needs_a_server() {
    let cli = Cli::try_parse_from([
        "firemage",
        "manifest",
        "apply",
        "m.toml",
        "--from",
        "build",
        "--quiet",
        "--no-run",
        "--output-dir",
        "out",
        "--timeout",
        "5",
        "--rebuild",
    ])
    .unwrap();
    let Command::Manifest(firemage_cli_manifest::Command::Apply {
        manifest,
        no_run,
        from,
        quiet,
        output_dir,
        timeout,
        rebuild,
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(manifest, std::path::Path::new("m.toml"));
    assert!(no_run && quiet && rebuild);
    assert_eq!(from.as_deref(), Some("build"));
    assert_eq!(output_dir, std::path::Path::new("out"));
    assert_eq!(timeout, 5);
    let cli = Cli::try_parse_from(["firemage", "manifest", "apply", "m.toml"]).unwrap();
    let Command::Manifest(firemage_cli_manifest::Command::Apply {
        output_dir,
        timeout,
        rebuild,
        ..
    }) = cli.command
    else {
        panic!()
    };
    assert!(!rebuild);
    assert_eq!(output_dir, std::path::Path::new("outputs"));
    assert_eq!(timeout, 3600);
    let cli =
        Cli::try_parse_from(["firemage", "manifest", "validate", "m.toml", "--print"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Manifest(firemage_cli_manifest::Command::Offline(
            firemage_cli_manifest::Offline::Validate { print: true, .. }
        ))
    ));
    // A download must be pinned; the manifest validator refuses it anyway.
    let unpinned = [
        "firemage",
        "manifest",
        "add",
        "kernel",
        "--name",
        "k",
        "--alias",
        "a",
        "--download",
        "https://x/y",
    ];
    assert!(Cli::try_parse_from(unpinned).is_err());
    // An entry needs a local file or a download; neither used to be accepted until validate.
    let sourceless = [
        "firemage", "manifest", "add", "kernel", "--name", "k", "--alias", "a",
    ];
    assert!(Cli::try_parse_from(sourceless).is_err());
    let sourceless = ["firemage", "manifest", "add", "asset", "--alias", "a"];
    assert!(Cli::try_parse_from(sourceless).is_err());
    let downloaded = [
        "firemage",
        "manifest",
        "add",
        "asset",
        "--alias",
        "a",
        "--filename",
        "f",
        "--download",
        "https://x/y",
        "--sha256",
        "h",
    ];
    assert!(Cli::try_parse_from(downloaded).is_ok());
}

#[test]
fn secret_forms_name_one_value_source_or_a_declaration_file() {
    let parse = |args: &[&str]| {
        let base = ["firemage", "manifest", "add", "-f", "m.toml", "secret"];
        Cli::try_parse_from(base.iter().chain(args)).is_ok()
    };
    assert!(parse(&["s"]));
    assert!(parse(&["s", "--env", "S"]));
    assert!(parse(&["s", "--value-file", "/keys/s"]));
    assert!(parse(&["--file", "common/secrets.toml", "--inline"]));
    assert!(!parse(&[]));
    assert!(!parse(&["s", "--env", "S", "--value-file", "k"]));
    assert!(!parse(&["s", "--file", "common/secrets.toml"]));
    assert!(!parse(&["s", "--inline"]));
}
