use clap::Parser;
use firemage_config::Config;
use firemage_config::Server;
use firemage_wire::ExtractionIsolation;

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
}

#[test]
fn extraction_isolation_defaults_parses_and_flags_win_over_the_file() {
    assert_eq!(
        Server::default().extraction_isolation(),
        ExtractionIsolation::Full
    );
    let file: Config = toml::from_str("[server]\nextraction_isolation = \"namespaces\"\n").unwrap();
    assert_eq!(
        file.server.extraction_isolation(),
        ExtractionIsolation::Namespaces
    );
    assert!(toml::from_str::<Config>("[server]\nextraction_isolation = \"bogus\"\n").is_err());
    let options = Options::try_parse_from(["firemage", "--extraction-isolation", "none"]).unwrap();
    let merged = options.server.into_settings().merge(file.server);
    assert_eq!(merged.extraction_isolation(), ExtractionIsolation::None);
    let error = match Options::try_parse_from(["firemage", "--extraction-isolation", "bogus"]) {
        Ok(_) => panic!("bogus level accepted"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains("must be full, namespaces or none"),
        "{error}"
    );
}
