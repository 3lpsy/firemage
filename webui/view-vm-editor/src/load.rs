use crate::fields::Fields;
use crate::registry;
use crate::state::{kind_of, monitoring_of, optional_json};
use dioxus::prelude::*;
use firemage_webui_component_web_shell::TerminalForm;
use firemage_webui_provider_api::text;
use serde_json::Value;

impl Fields {
    /// Replaces every guided field from a spec, as when Guided setup reads back the TOML tab.
    pub fn load(mut self, value: &Value) {
        self.guest_agent.set(value["guest_agent"] == true);
        self.memory_reclaim
            .set(value["memory_management"]["reclaim"] == true);
        self.services
            .set(firemage_webui_component_services::from_spec(value));
        self.mounts
            .set(firemage_webui_component_mounts::from_spec(value));
        self.mount_init.set(value["mount_init"] == "managed-v1");
        self.volumes
            .set(firemage_webui_component_volumes::from_spec(value));
        self.name.set(text(value, "name"));
        self.description.set(text(value, "description"));
        self.userdata.set(text(value, "userdata"));
        self.userdata_asset.set(text(value, "userdata_asset"));
        self.userdata_asset_refresh.set(
            serde_json::from_value(value["userdata_asset_refresh"].clone()).unwrap_or_default(),
        );
        self.userdata_from_asset
            .set(value["userdata_asset"].is_string());
        self.boot_args.set(text(value, "boot_args"));
        self.mode.set(
            if value["socket"].is_string() {
                "socket"
            } else {
                "managed"
            }
            .into(),
        );
        self.isolation.set(
            value["security"]["mode"]
                .as_str()
                .unwrap_or("jailed")
                .into(),
        );
        self.socket.set(text(value, "socket"));
        self.kernel.set(text(&value["kernel"], "name"));
        self.source
            .set(value["rootfs"]["kind"].as_str().unwrap_or("oci").into());
        self.rootfs.set(
            value["rootfs"]["path"]
                .as_str()
                .or(value["rootfs"]["url"].as_str())
                .or(value["rootfs"]["image"].as_str())
                .unwrap_or_default()
                .into(),
        );
        self.connection
            .set(serde_json::from_value(value["rootfs"]["connection"].clone()).ok());
        self.rootfs_sha.set(text(&value["rootfs"], "sha256"));
        self.rootfs_size.set(
            value["rootfs"]["size_mib"]
                .as_u64()
                .unwrap_or(2048)
                .to_string(),
        );
        self.kind.set(kind_of(value));
        self.keep_latest.set(optional_json(&value["keep_latest"]));
        self.command
            .set(optional_json(&value["workload"]["command"]));
        self.terminal
            .set(value["terminal"].as_bool().unwrap_or(false));
        self.web_terminal.set(value["web_terminal"].is_object());
        self.shell_command
            .set(optional_json(&value["web_terminal"]["command"]));
        self.shell_sessions.set(TerminalForm::from_spec(value));
        self.metadata.set(optional_json(&value["metadata"]));
        self.registry.set(registry::RegistryForm::from_value(
            &value["rootfs"]["registry"],
        ));
        self.vcpus
            .set(value["vcpus"].as_u64().unwrap_or(1).to_string());
        self.memory
            .set(value["memory_mib"].as_u64().unwrap_or(256).to_string());
        self.network.set(text(&value["network"], "network"));
        self.address.set(text(&value["network"], "address"));
        self.address6.set(text(&value["network"], "address6"));
        self.mac
            .set(value["network"]["mac"].as_str().unwrap_or_default().into());
        self.monitoring.set(monitoring_of(value));
        self.attachments
            .set(firemage_webui_component_asset_attachments::from_spec(value));
    }
}
