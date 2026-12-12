use dioxus::prelude::*;
use firemage_wire::VmSpec;
use serde_json::Value;

pub fn use_raw_usb_requirement(id: &str) -> Resource<Result<bool, String>> {
    let id = id.to_owned();
    use_resource(use_reactive((&id,), move |(id,)| async move {
        if id.is_empty() {
            return Ok(false);
        }
        let value = firemage_webui_provider_api::get(&format!(
            "/v1/vms/{}/hardware",
            firemage_webui_provider_api::encode(&id)
        ))
        .await?;
        let hardware: firemage_wire::VmHardware =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        Ok(hardware
            .desired
            .grants
            .iter()
            .any(|grant| grant.access == firemage_wire::HardwareAccess::RawUsb))
    }))
}

#[component]
pub fn GuestAgent(spec: Value, id: String) -> Element {
    let raw = use_raw_usb_requirement(&id);
    let Ok(spec) = serde_json::from_value::<VmSpec>(spec) else {
        return rsx! { p { class: "notice", "Guest agent configuration could not be read." } };
    };
    let raw_usb = matches!(raw.read().as_ref(), Some(Ok(true)));
    let enabled = spec.is_guest_agent_enabled();
    let needs_configuration = raw_usb && !spec.is_provisioned();
    let mut reasons = spec.guest_agent_reasons();
    reasons.extend(
        firemage_wire::GuestAgentFeatures {
            raw_usb,
            ..Default::default()
        }
        .reasons(),
    );
    let reasons = reasons.join(", ");
    rsx! {
        section { id: "boot-guest-agent",
            h4 { "Guest agent" }
            p { if raw.read().as_ref().is_none_or(Result::is_err) { "Checking guest agent requirements…" } else if needs_configuration { "Required, but not configured" } else if enabled { "Enabled" } else { "Disabled" } }
            if let Some(Err(message)) = raw.read().as_ref() { p { class: "notice", "Could not check hardware requirements: {message}" } }
            if !reasons.is_empty() { p { class: "small", "Required by: {reasons}." } }
            if needs_configuration { p { class: "notice", "Enable Guest agent in the VM configuration before starting this VM, or remove its raw USB access." } }
            if enabled {
                if spec.is_guest_agent_injected() {
                    p { class: "small muted", "Firemage installs the guest agent and configures the required boot setup and services." }
                } else {
                    p { class: "notice", "This disk must include the Firemage guest agent and an init system configured to start its required services. Firemage cannot install or start it automatically." }
                }
            }
        }
    }
}
