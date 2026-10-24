use crate::args::{Cli, Command as CliCommand, Resource};
use clap::{Parser, error::ErrorKind};

fn arguments<'a>(verb: &'a str, options: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["firemage", "identity", verb];
    if verb == "rotate" {
        args.push("forge-ssh-codex");
    }
    args.extend(["--alias", "forge-ssh-codex", "--purpose", "ssh_auth"]);
    args.extend_from_slice(options);
    args
}

#[test]
fn material_sources_allow_alias_purpose_and_import_options() {
    for verb in ["import", "validate", "rotate"] {
        for (source, value) in [
            ("--secret", "forge-ssh-codex"),
            ("--file", "-"),
            ("--generate", "ed25519"),
        ] {
            let args = arguments(verb, &[source, value, "--description", "Forgejo"]);
            let cli =
                Cli::try_parse_from(&args).unwrap_or_else(|error| panic!("{args:?}: {error}"));
            let CliCommand::Resource(Resource::Identity(command)) = cli.command else {
                panic!("expected credential command");
            };
            let material = match command {
                super::Command::Import(material) | super::Command::Validate(material) => material,
                super::Command::Rotate { name, material } => {
                    assert_eq!(name, "forge-ssh-codex");
                    material
                }
                _ => panic!("expected material command"),
            };
            assert_eq!(material.alias, "forge-ssh-codex");
            assert_eq!(material.purpose, "ssh_auth");
            assert_eq!(material.description, "Forgejo");
            assert_eq!(material.secret.is_some(), source == "--secret");
            assert_eq!(material.file.is_some(), source == "--file");
            assert_eq!(material.generate.is_some(), source == "--generate");
        }
    }
}

#[test]
fn material_requires_exactly_one_source() {
    for verb in ["import", "validate", "rotate"] {
        for options in [
            vec![],
            vec!["--file", "key", "--secret", "forge"],
            vec!["--file", "key", "--generate", "ed25519"],
            vec!["--secret", "forge", "--generate", "ed25519"],
        ] {
            let expected = if options.is_empty() {
                ErrorKind::MissingRequiredArgument
            } else {
                ErrorKind::ArgumentConflict
            };
            let error = Cli::try_parse_from(arguments(verb, &options))
                .err()
                .unwrap();
            assert_eq!(error.kind(), expected, "{verb}: {options:?}");
        }
    }
}

#[test]
fn material_metadata_remains_required() {
    for options in [
        vec![],
        vec!["--alias", "forge"],
        vec!["--purpose", "ssh_auth"],
    ] {
        let mut args = vec!["firemage", "identity", "import", "--secret", "forge"];
        args.extend(options);
        let error = Cli::try_parse_from(args).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
    }
}

#[test]
fn certificate_and_unlock_options_keep_their_constraints() {
    for options in [
        vec![
            "--file",
            "key",
            "--certificate",
            "cert.pub",
            "--passphrase",
            "--manual-unlock",
        ],
        vec!["--secret", "forge", "--certificate-asset", "certificate"],
        vec!["--generate", "ed25519", "--common-name", "agent"],
    ] {
        assert!(
            Cli::try_parse_from(arguments("import", &options)).is_ok(),
            "{options:?}"
        );
    }
    for options in [
        vec!["--generate", "ed25519", "--manual-unlock"],
        vec![
            "--file",
            "key",
            "--certificate",
            "cert.pub",
            "--certificate-asset",
            "certificate",
        ],
        vec!["--secret", "forge", "--common-name", "agent"],
    ] {
        assert!(
            Cli::try_parse_from(arguments("import", &options)).is_err(),
            "{options:?}"
        );
    }
}
