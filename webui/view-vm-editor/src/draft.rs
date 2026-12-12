use crate::{fields::Fields, merge};
use dioxus::prelude::{ReadableExt, WritableExt};
use serde_json::Value;

impl Fields {
    pub fn apply_section(mut self, kind: &str, value: &Value) {
        if kind == "boot" {
            self.userdata
                .set(firemage_webui_provider_api::text(value, "userdata"));
            self.userdata_asset
                .set(firemage_webui_provider_api::text(value, "userdata_asset"));
            self.userdata_asset_refresh.set(
                serde_json::from_value(value["userdata_asset_refresh"].clone()).unwrap_or_default(),
            );
            self.userdata_from_asset
                .set(value["userdata_asset"].is_string());
            self.attachments
                .set(firemage_webui_component_asset_attachments::from_spec(value));
        }
    }

    pub fn value(self, base: &Value, is_draft: bool) -> Result<Value, String> {
        let generated = if is_draft {
            self.form().draft()?
        } else {
            self.form().spec()?
        };
        let mut value = merge::merge_guided(base, generated);
        value["attachments"] = serde_json::to_value(
            firemage_webui_component_asset_attachments::attachments(&self.attachments.read())?,
        )
        .map_err(|error| error.to_string())?;
        value["secret_attachments"] = serde_json::to_value(
            firemage_webui_component_asset_attachments::secret_attachments(
                &self.attachments.read(),
            )?,
        )
        .map_err(|error| error.to_string())?;
        firemage_webui_component_services::apply(&mut value, &self.services.read())?;
        firemage_webui_component_mounts::apply(
            &mut value,
            &self.mounts.read(),
            (self.mount_init)(),
        )?;
        firemage_webui_component_volumes::apply(&mut value, &self.volumes.read())?;
        let resident_feature =
            (self.web_terminal)() || !self.mounts.read().is_empty() || (self.mount_init)();
        value["guest_agent"] =
            serde_json::json!((self.guest_agent)() || ((self.raw_usb)() && !resident_feature));
        value["memory_management"] = serde_json::json!({"reclaim": (self.memory_reclaim)()});
        Ok(value)
    }
}

/// The submitted spec, checked against the stored `original` (Null for a new VM), whose
/// name an edit may keep.
pub fn validate(mut value: Value, original: &Value) -> Result<Value, String> {
    if !value["socks_listener"].is_null() {
        value["socks_listener"] =
            firemage_webui_view_egress::validate_listener(&value["socks_listener"])?;
    }
    let spec: firemage_wire::VmSpec =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    spec.validate().map_err(|error| error.to_string())?;
    firemage_wire::ensure_alias_change("VM name", &spec.name, original["name"].as_str())
        .map_err(|error| error.to_string())?;
    let value = serde_json::to_value(spec).map_err(|error| error.to_string())?;
    if original.is_object()
        && (original["socket"] != value["socket"]
            || original["security"]["mode"] != value["security"]["mode"])
    {
        return Err("Runtime socket and isolation mode are fixed at creation.".into());
    }
    Ok(value)
}
