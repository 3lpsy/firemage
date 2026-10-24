use crate::{
    fields::Fields,
    sections::{GUEST_AGENT, Section},
};
use dioxus::prelude::*;
use serde_json::Value;

#[component]
pub fn GuestAgent(fields: Fields, vm: Value, active: bool) -> Element {
    let mut requested = fields.guest_agent;
    let reasons = firemage_wire::GuestAgentFeatures {
        raw_usb: (fields.raw_usb)(),
        terminal_sessions: (fields.web_terminal)(),
        synchronized_folders: !fields.mounts.read().is_empty(),
        managed_mount_initialization: (fields.mount_init)(),
        persistent_volumes: !fields.volumes.read().is_empty(),
        ipv6_network_setup: !(fields.address6)().is_empty(),
    }
    .reasons();
    let required = !reasons.is_empty();
    let enabled = requested() || required;
    rsx! {
        Section { spec: GUEST_AGENT, summary: if required { "Required" } else if enabled { "Enabled" } else { "Disabled" }, vm, field: "guest_agent", restart: true,
            label { class: "switch-row", span { "Enable guest agent" }
                input { id: "vm-guest-agent", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: enabled,
                    disabled: active || required || (fields.mode)() == "socket", onchange: move |event| requested.set(event.checked()) }
            }
            if required { p { class: "small", "Required by: {reasons.join(\", \")}. Disable those features before turning the agent off." } }
            if enabled {
                if (fields.source)() == "oci" && (fields.mode)() != "socket" { p { class: "small muted", "Firemage installs the guest agent and starts the required services automatically." } }
                else { p { class: "notice", "This disk must include the Firemage guest agent and an init system configured to start its required services. Firemage cannot install or start it automatically." } }
            }
        }
    }
}
