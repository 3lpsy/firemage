use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Args)]
pub struct Login {
    #[arg(long)]
    pub refresh: bool,
}
#[derive(Subcommand)]
pub enum ApiToken {
    List,
    Create {
        name: String,
        #[arg(long, help = "Expiration as Unix timestamp in seconds")]
        expires_at: i64,
        /// `provision` limits the token to manifests, secrets, identities, config and updates.
        #[arg(long, default_value = "full", value_parser = parse_scope)]
        scope: firemage_wire::ApiTokenScope,
        /// Save the generated key in the explicitly selected profile without printing it.
        #[arg(long)]
        save: bool,
    },
    Delete {
        id: String,
    },
}
#[derive(Subcommand)]
pub enum User {
    /// Create the first administrator locally, before starting the server.
    Bootstrap {
        username: String,
        #[command(flatten)]
        server: Box<firemage_cli_config::ServerArgs>,
    },
    List,
    Get {
        id: String,
    },
    Create {
        username: String,
        #[arg(long)]
        admin: bool,
        #[arg(long)]
        oidc_subject: Option<String>,
    },
    /// Replace a user's settings; prompts for a new password with --password.
    Update {
        id: String,
        /// The user's name (the global --username is the login).
        #[arg(long = "name")]
        username: String,
        #[arg(long)]
        admin: bool,
        #[arg(long)]
        disabled: bool,
        #[arg(long)]
        password: bool,
        /// Remove the password, so the user signs in with OIDC only.
        #[arg(long, conflicts_with = "password")]
        clear_password: bool,
        #[arg(long, conflicts_with = "clear_oidc")]
        oidc_subject: Option<String>,
        #[arg(long)]
        clear_oidc: bool,
    },
    Delete {
        id: String,
    },
}
#[derive(Subcommand)]
pub enum ConfigCommand {
    Show,
    /// Check a TOML file against the running server without saving.
    Validate {
        file: PathBuf,
        #[arg(long)]
        revision: String,
    },
    Update {
        file: PathBuf,
        #[arg(long)]
        revision: String,
    },
}

#[derive(Subcommand)]
pub enum HostUpdate {
    Status,
    Check {
        #[arg(long)]
        version: String,
    },
    Install {
        #[arg(long)]
        version: String,
    },
}

fn parse_scope(value: &str) -> anyhow::Result<firemage_wire::ApiTokenScope> {
    firemage_wire::ApiTokenScope::parse(value)
        .map_err(|_| anyhow::anyhow!("expected full or provision"))
}
