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
        server: Box<firemage_config::Server>,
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
