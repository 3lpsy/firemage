macro_rules! ensure { ($condition:expr, $($message:tt)*) => { if !$condition { return Err(anyhow::anyhow!($($message)*).into()); } }; }
pub(crate) use ensure;
mod addressing;
mod app;
mod attachments;
mod disposition;
mod duplicate;
mod error;
mod identity;
mod if_match;
mod login;
mod oidc;
mod oidc_replay;
mod request_log;
mod resources;
mod tokens;
mod users;
mod vm_config;
mod vm_updates;
mod volumes;
pub use app::*;
mod serve;
mod state;
pub use serve::{serve, serve_managed};
pub use state::App;

mod assets;
mod browser;

mod image_cache;
mod management;

mod secrets;

mod egress;

mod socket;

mod kernels;

mod asset_text;
mod file_assets;

mod terminal;

mod logs;

mod guest_files;
mod hardware;

mod snapshots;

mod egress_catalog;

mod web_shell;

mod launch_plan;

mod runs;

mod network_monitor;

mod manifest;

mod mounts;
mod services;

mod tcp;
#[cfg(test)]
#[path = "tests/tcp_tests.rs"]
mod tcp_tests;

mod catalog_pages;
mod managed_identities;

mod oidc_transport;

#[cfg(test)]
#[path = "tests/oidc_routing_tests.rs"]
mod oidc_routing_tests;

#[cfg(test)]
#[path = "tests/oidc_tls_tests.rs"]
mod oidc_tls_tests;

#[cfg(test)]
#[path = "tests/vault_routing_tests.rs"]
mod vault_routing_tests;

mod updater;

mod update_install;
