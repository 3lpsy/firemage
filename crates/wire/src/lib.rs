mod alias;
mod asset_policy;
mod asset_source;
mod asset_source_validation;
pub use asset_policy::*;
pub use asset_source::*;
pub use asset_source_validation::{normalize_git_url, validate_git_url};
mod auth;
mod kind;
mod network;
mod registry;
mod vm;
mod vm_config;
mod workload;
pub use alias::*;
pub use auth::*;
pub use kind::*;
pub use network::*;
pub use registry::*;
pub use vm::*;
pub use vm_config::*;
pub use workload::*;

pub fn ensure_name(value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "name must contain 1-64 letters, digits, underscores or hyphens"
    );
    Ok(())
}

mod secret;
pub use secret::*;

mod environment;
pub use environment::*;
pub use firemage_egress_policy::*;

mod boot;
pub use boot::*;

mod security;
pub use security::*;

mod kernel;
pub use kernel::*;

mod file_asset;
pub use file_asset::*;
mod file_asset_text;
pub use file_asset_text::*;

mod terminal;
pub use terminal::*;
mod shell;
pub use shell::*;
mod shell_launch;
pub use shell_launch::*;
mod shell_listing;
pub use shell_listing::*;

mod secret_attachment;
pub use secret_attachment::*;

mod guest_file;
pub use guest_file::*;

mod snapshot;
pub use snapshot::*;
mod egress_catalog;
pub use egress_catalog::*;

mod launch_plan;
pub use launch_plan::*;

mod run;
pub use run::*;

mod host;
pub use host::*;
mod image_cache;
pub use image_cache::*;
mod egress_status;
pub use egress_status::*;
mod log;
pub use log::*;
mod monitoring;
pub use monitoring::*;
mod network_event;
pub use network_event::*;

mod manifest;
pub use manifest::*;

mod mount;
pub use mount::*;

mod credential_provider;
pub use credential_provider::*;

mod mount_config;
pub use mount_config::*;

mod snapshot_egress;

mod websocket;
pub use websocket::*;

mod svcmap;
pub use svcmap::*;

mod service_event;
pub use service_event::*;

pub use firemage_hardware_types::*;

#[cfg(test)]
#[path = "tests/redaction_tests.rs"]
mod redaction_tests;

mod pagination;
pub use pagination::*;

pub use firemage_managed_identity_types::*;

pub use firemage_outbound_types::{
    DelegatedHosts, DestinationDns, GrantOwner, GrantProxy, OutboundConnection,
    OutboundDnsDelegation, OutboundRoute, OwnerRef, ProxyRef,
};

mod policy_attachments;
pub use policy_attachments::{MAX_EGRESS_POLICIES, PolicyAttachments};

mod resource_source;
pub use resource_source::{RemoteResourceSource, ResourceSourceKind, ResourceSourceView};
