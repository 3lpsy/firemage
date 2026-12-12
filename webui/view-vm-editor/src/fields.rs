//! Guided asset, capacity, and network fields.
use dioxus::prelude::*;
#[derive(Clone, Copy, PartialEq)]
pub struct Fields {
    pub raw_usb: Signal<bool>,
    pub guest_agent: Signal<bool>,
    pub memory_reclaim: Signal<bool>,
    pub services: Signal<Vec<firemage_wire::ServiceAttachment>>,
    pub mounts: Signal<Vec<firemage_webui_component_mounts::MountForm>>,
    pub mount_init: Signal<bool>,
    pub volumes: Signal<Vec<firemage_webui_component_volumes::VolumeForm>>,
    pub attachments: Signal<Vec<firemage_webui_component_asset_attachments::AttachmentForm>>,
    pub name: Signal<String>,
    /// One line of plain text; blank omits it.
    pub description: Signal<String>,
    pub mode: Signal<String>,
    pub isolation: Signal<String>,
    pub socket: Signal<String>,
    pub kernel: Signal<String>,
    pub source: Signal<String>,
    pub rootfs: Signal<String>,
    pub connection: Signal<Option<firemage_wire::OutboundConnection>>,
    pub rootfs_sha: Signal<String>,
    pub rootfs_size: Signal<String>,
    /// `persistent` or `job`.
    pub kind: Signal<String>,
    /// Jobs: finished runs to keep; blank keeps every run.
    pub keep_latest: Signal<String>,
    pub command: Signal<String>,
    pub terminal: Signal<bool>,
    pub web_terminal: Signal<bool>,
    pub shell_command: Signal<String>,
    pub shell_sessions: Signal<firemage_webui_component_web_shell::TerminalForm>,
    pub metadata: Signal<String>,
    pub registry: Signal<crate::registry::RegistryForm>,
    pub vcpus: Signal<String>,
    pub memory: Signal<String>,
    pub network: Signal<String>,
    pub address: Signal<String>,
    pub address6: Signal<String>,
    pub mac: Signal<String>,
    /// Network monitoring: `off`, `metadata` or `pcap`.
    pub monitoring: Signal<String>,
    pub userdata: Signal<String>,
    /// Userdata asset ID, used when `userdata_from_asset` is set.
    pub userdata_asset: Signal<String>,
    pub userdata_asset_refresh: Signal<firemage_wire::AssetRefreshPolicy>,
    pub userdata_from_asset: Signal<bool>,
    pub boot_args: Signal<String>,
}
