use dioxus::prelude::*;
use firemage_webui_component_controls::Info;

#[component]
pub fn Header(#[props(default)] actions: Option<Element>) -> Element {
    rsx! {
        div { class: "heading compact vm-tab-heading shell-toolbar",
            h3 { "Web Shell"
                Info { title: "Web Shell", "Opens a separate guest shell using the configured command. Leaving this tab closes the shell and its processes. Reconnecting starts a new shell; displayed output is kept." }
            }
            {actions}
        }
    }
}
