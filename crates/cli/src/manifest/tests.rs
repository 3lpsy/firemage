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
    ])
    .unwrap();
    let Command::Manifest(super::Command::Apply {
        manifest,
        no_run,
        from,
        quiet,
        output_dir,
        timeout,
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(manifest, std::path::Path::new("m.toml"));
    assert!(no_run && quiet);
    assert_eq!(from.as_deref(), Some("build"));
    assert_eq!(output_dir, std::path::Path::new("out"));
    assert_eq!(timeout, 5);
    let cli = Cli::try_parse_from(["firemage", "manifest", "apply", "m.toml"]).unwrap();
    let Command::Manifest(super::Command::Apply {
        output_dir,
        timeout,
        ..
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(output_dir, std::path::Path::new("outputs"));
    assert_eq!(timeout, 3600);
    let cli = Cli::try_parse_from(["firemage", "manifest", "validate", "m.toml"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Manifest(super::Command::Offline(
            super::command::Offline::Validate { .. }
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
