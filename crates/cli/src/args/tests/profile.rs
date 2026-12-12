use super::super::Cli;
use clap::{CommandFactory, FromArgMatches, Parser, parser::ValueSource};
use firemage_cli_profile::Inputs;

#[test]
fn local_commands_reject_explicit_selection_and_ignore_the_environment() {
    for args in [
        vec!["doctor"],
        vec!["serve"],
        vec!["direct", "doctor"],
        vec!["manifest", "validate", "manifest.toml"],
        vec!["profile", "list"],
        vec!["user", "bootstrap", "operator"],
    ] {
        let mut argv = vec!["firemage", "-s", "build"];
        argv.extend(args);
        let cli = Cli::try_parse_from(argv).unwrap();
        assert!(cli.command.is_local());
        assert!(
            Inputs {
                name: Some("build".into()),
                selection_source: Some(ValueSource::CommandLine),
                ..Default::default()
            }
            .ensure_local()
            .is_err()
        );
        let input = Inputs {
            name: Some("invalid/name".into()),
            selection_source: Some(ValueSource::EnvVariable),
            ..Default::default()
        };
        assert!(input.ensure_local().is_ok());
    }
    for argv in [
        vec!["firemage", "-s", "build", "whoami"],
        vec!["firemage", "whoami", "-s", "build"],
    ] {
        let matches = Cli::command().try_get_matches_from(argv).unwrap();
        let cli = Cli::from_arg_matches(&matches).unwrap();
        assert_eq!(
            Inputs::from_matches(cli.server_profile, &matches).selection_source,
            Some(ValueSource::CommandLine)
        );
    }
    Cli::command().debug_assert();
}

#[test]
fn empty_explicit_server_flag_is_invalid_instead_of_falling_back_to_the_default() {
    let matches = Cli::command()
        .try_get_matches_from(["firemage", "--server", "", "whoami"])
        .unwrap();
    let cli = Cli::from_arg_matches(&matches).unwrap();
    let input = Inputs::from_matches(cli.server_profile, &matches);
    assert_eq!(input.name.as_deref(), Some(""));
    assert!(input.name().is_err());
}
