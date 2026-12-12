use firemage_server_extractors::{ensure, error, if_match};
mod addressing;
mod app;
mod attachments;
mod duplicate;
mod identity;
mod login;
mod oidc;
mod oidc_replay;
mod request_log;
mod resources;
mod token_scope;
mod tokens;
mod users;
mod vm_config;
mod vm_logs;
mod vm_updates;
pub use app::*;
mod serve;
mod state;
pub use serve::{serve, serve_managed};
pub use state::App;

mod assets;
mod browser;

mod management;

mod egress;

mod socket;

mod terminal;

mod hardware;

mod egress_catalog;

mod web_shell;

mod launch_plan;

mod manifest;
mod manifest_bundle;

mod mounts;
mod services;

mod tcp;
#[cfg(test)]
mod tests;

mod catalog_pages;
mod managed_identities;

mod oidc_transport;

mod updater;

mod update_install;
