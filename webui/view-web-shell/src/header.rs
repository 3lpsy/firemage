use dioxus::prelude::*;
use firemage_webui_component_controls::Info;

#[component]
pub fn Header(#[props(default)] actions: Option<Element>) -> Element {
    rsx! {
        div { class: "heading compact vm-tab-heading shell-toolbar",
            h3 { "Web Shell"
                Info { title: "Web Shell", "An ephemeral shell runs the configured command and ends, with its processes, when you leave this tab; reconnecting starts a new one and keeps the displayed output. Named sessions and the main process keep running when you leave or detach, and replay their recent output when you attach again." }
            }
            {actions}
        }
    }
}
