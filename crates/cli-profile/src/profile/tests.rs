mod resolution;
mod sessions;
mod storage;

use super::{Inputs, Resolved};
use firemage_config::{Client, Config};

fn config(text: &str) -> Client {
    firemage_redact::from_toml::<Config>(text).unwrap().client
}

fn selected(name: &str) -> Inputs {
    Inputs {
        name: Some(name.into()),
        selection_source: Some(clap::parser::ValueSource::CommandLine),
        ..Default::default()
    }
}

fn resolved(settings: Client) -> Resolved {
    Resolved {
        snapshot: settings.clone(),
        settings,
        name: Some("build".into()),
        explicit: true,
        overridden: vec![],
        session_override: false,
        config_path: None,
    }
}

fn token(value: &str) -> firemage_wire::Token {
    firemage_wire::Token {
        token: value.into(),
        expires_at: firemage_queries::now() + 3600,
    }
}
