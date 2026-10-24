use crate::AttachmentForm;
use dioxus::prelude::*;
use firemage_webui_component_controls::Info;
use firemage_wire::{AssetDirectoryMode, AssetInstallPolicy, AssetRefreshPolicy};

#[component]
pub fn AttachmentPolicy(
    mut value: Signal<Vec<AttachmentForm>>,
    index: usize,
    is_remote: bool,
    is_git: bool,
) -> Element {
    let form = value.read()[index].clone();
    rsx! { div { class: "form-grid",
        if is_remote {
            div { class: "field",
                div { class: "secret-field-label", label { r#for: "asset-refresh-{index}", "Refresh source" }
                    Info { title: "Refresh source", "Refresh on prepare/start fetches a fresh URL file or Git checkout before each operation. A failed fetch blocks it. Saving an attachment never fetches. Cached uses the latest successful shared cache, including manual refreshes. Commit and checksum pins remain fixed." } }
                select { id: "asset-refresh-{index}", disabled: form.install == AssetInstallPolicy::Once,
                    value: if form.refresh == AssetRefreshPolicy::OnStart { "on_start" } else { "cached" },
                    onchange: move |e| value.write()[index].refresh = if e.value() == "on_start" { AssetRefreshPolicy::OnStart } else { AssetRefreshPolicy::Cached },
                    option { value: "cached", "Use cached version" }
                    option { value: "on_start", "Refresh on prepare/start" }
                }
            }
        }
        div { class: "field",
            div { class: "secret-field-label", label { r#for: "asset-install-{index}", "Install files" }
                Info { title: "Install files", "Every start installs the selected cached version on each boot. Once installs on the first successful boot for this attachment and preserves later guest changes. A fresh Job run or rebuilt root disk installs again. Once uses cached content and disables automatic refresh." } }
            select { id: "asset-install-{index}", value: if form.install == AssetInstallPolicy::Once { "once" } else { "every_start" },
                onchange: move |e| {
                    let mut forms = value.write();
                    forms[index].install = if e.value() == "once" { AssetInstallPolicy::Once } else { AssetInstallPolicy::EveryStart };
                    if forms[index].install == AssetInstallPolicy::Once { forms[index].refresh = AssetRefreshPolicy::Cached; }
                },
                option { value: "every_start", "Every start" }
                option { value: "once", "Once" }
            }
        }
        if is_git {
            div { class: "field",
                div { class: "secret-field-label", label { r#for: "asset-directory-mode-{index}", "Existing contents" }
                    Info { title: "Existing contents", "Replace removes all previous files in the destination directory, including untracked files. Overlay overwrites matching paths and keeps unrelated files. Git metadata is replaced in both modes. Replace suits fresh Jobs; Once can suit persistent VMs that manage their own checkout." } }
                select { id: "asset-directory-mode-{index}", value: if form.directory_mode == AssetDirectoryMode::Overlay { "overlay" } else { "replace" },
                    onchange: move |e| value.write()[index].directory_mode = if e.value() == "overlay" { AssetDirectoryMode::Overlay } else { AssetDirectoryMode::Replace },
                    option { value: "replace", "Replace directory" }
                    option { value: "overlay", "Overlay directory" }
                }
            }
        }
    } }
}
