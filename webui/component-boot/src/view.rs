use dioxus::prelude::*;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_component_controls::*;
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::BootTab;
use serde_json::Value;

#[component]
pub fn Boot(vm: Value, tab: BootTab, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut editing = use_signal(|| None::<bool>);
    let can_edit = matches!(vm["state"].as_str(), Some("defined" | "stopped" | "failed"));
    rsx! {
        if matches!(tab, BootTab::Userdata | BootTab::Files) {
            div { class: "heading compact vm-tab-heading",
                h3 { if tab == BootTab::Userdata { "Userdata" } else { "Boot files" }
                    Info { title: "Guest initialization",
                        p { "Boot files are copied into the guest with their configured numeric owner, group and permissions. OCI guest setup prepares networking, loads /firemage/input/firemage/environment.sh and copies files before running userdata with /bin/sh. The image command starts afterwards." }
                        p { "Custom VM images must implement the seed initialization sequence. Attaching a seed disk alone does not run scripts." }
                    }
                }
                div { class: "actions",
                    if tab == BootTab::Userdata {
                        if let Some(script) = vm["spec"]["userdata"].as_str() {
                            CopyButton { source: CopySource::Text(script.to_owned()), label: "Copy userdata script" }
                        }
                    }
                    if auth.is_admin() {
                        button { disabled: !can_edit, onclick: move |_| editing.set(Some(tab == BootTab::Userdata)),
                            if tab == BootTab::Userdata { "Edit userdata" } else { "Configure boot inputs" }
                        }
                    }
                }
            }
        }
        match tab {
            BootTab::Userdata => rsx! {
                if let Some(script) = vm["spec"]["userdata"].as_str() {
                    CodeView { id: "boot-userdata-script", source: script.to_owned(), syntax: Syntax::Shell }
                } else if let Some(id) = vm["spec"]["userdata_asset"].as_str() {
                    crate::AssetPreview { key: "{id}", id: id.to_owned(), view_id: "boot-userdata-script", edit: true }
                } else { p { class: "small muted", "No userdata script configured." } }
                if auth.is_admin() { p { class: "small muted", "Changes apply on the next start. Stop the VM before changing its userdata source." } }
            },
            BootTab::MemoryManagement => rsx! { crate::memory::MemoryManagement { vm: vm.clone(), onchanged } },
            BootTab::Files => rsx! { crate::inventory::BootFiles { vm: vm.clone() } },
            BootTab::Configuration | BootTab::SeedDisk => rsx! { crate::launch_plan::LaunchPlan { key: "{tab:?}", id: vm["id"].as_str().unwrap_or_default().to_owned(), vm: vm.clone(), tab } },
        }
        if let Some(userdata_only) = editing() {
            crate::BootEditor { vm: vm.clone(), userdata_only, onclose: move |_| editing.set(None), onsaved: move |_| { editing.set(None); onchanged.call(()); } }
        }
    }
}
