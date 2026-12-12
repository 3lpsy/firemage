use super::{
    conflict::ConflictNotice,
    model::{not_editable_note, short_sha, usage_summary, usages},
    state::AssetState,
    strip::{StripEnd, StripStart},
    usage::UsedBy,
};
use crate::replace::ReplaceFile;
use dioxus::prelude::*;
use firemage_webui_component_code::CodeEditor;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::AccessRequired;
use firemage_webui_provider_api::{encode, get, timestamp};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{leave, use_leave_guard};
use firemage_wire::{FileAsset, Vm};

/// `/assets/{id}`: administrators edit text assets here; other assets keep download and replace.
#[component]
pub fn AssetPage(id: String) -> Element {
    if !use_auth().is_admin() {
        return rsx! { AccessRequired { resource: "an asset", href: "/assets", page: "Assets" } };
    }
    if firemage_wire::ensure_asset_id(&id).is_err() {
        return rsx! { Notice { message: "Unknown asset." } Link { to: "/assets", "Back to Assets" } };
    }
    rsx! { AssetEditor { id } }
}

#[component]
fn AssetEditor(id: String) -> Element {
    let auth = use_auth();
    let state = AssetState::use_new(&id);
    let credential_usage = crate::credential_usage::use_credential_usage(id.clone());
    let can_edit = crate::credential_usage::is_unreferenced(credential_usage);
    let vms = use_resource(|| async {
        serde_json::from_value::<Vec<Vm>>(get("/v1/vms").await?).map_err(|e| e.to_string())
    });
    let dirty = use_memo(move || state.is_dirty());
    let mut leaving = use_leave_guard(dirty);
    let mut overwrite = use_signal(|| false);
    let mut reloading = use_signal(|| false);
    let mut replacing = use_signal(|| false);
    let baseline = use_memo(move || state.saved().map(|saved| saved.content).unwrap_or_default());
    let asset = match &*state.loaded.read() {
        None => return rsx! { p { role: "status", "Loading asset…" } },
        Some(Err(message)) => {
            return rsx! { Notice { message: message.clone() } Link { to: "/assets", "Back to Assets" } };
        }
        Some(Ok(text)) => text.asset.clone(),
    };
    let editable = state.saved().is_some() && can_edit;
    let reason = state
        .loaded
        .read()
        .as_ref()
        .and_then(|text| text.as_ref().ok()?.reason);
    let rows = vms
        .read()
        .as_ref()
        .and_then(|vms| vms.as_ref().ok())
        .map(|vms| usages(vms, &asset.id));
    let busy = (state.busy)();
    let save = move |expected: String| state.save(expected, auth.csrf());
    // Saves against the loaded version; reads it at call time so the closure stays `Copy`.
    let save_current = move || {
        if let Some(loaded) = state.asset()
            && state.is_dirty()
            && !(state.busy)()
            && crate::credential_usage::is_unreferenced(credential_usage)
        {
            save(loaded.sha256);
        }
    };
    rsx! {
        style { {include_str!("style.css")} }
        section { class: if editable { "asset-page fill" } else { "asset-page" },
            onkeydown: move |event: KeyboardEvent| {
                let modifiers = event.modifiers();
                if (modifiers.ctrl() || modifiers.meta()) && event.key() == Key::Character("s".into()) {
                    event.prevent_default();
                    save_current();
                }
            },
            div { class: "asset-title",
                div {
                    Link { class: "back-link", to: "/assets", Icon { name: "chevron-left", size: 14 } "Assets" }
                    span { class: "sep" }
                    h1 { "{asset.alias}" }
                }
                div { class: "actions",
                    a { class: "button", href: "/v1/assets/{encode(&asset.id)}/content", download: "{asset.filename}",
                        Icon { name: "download", size: 14 } "Download"
                    }
                    button { r#type: "button", disabled: busy || dirty() || !can_edit,
                        title: if dirty() { "Save or revert your edits first" } else { "Upload new contents for this asset" },
                        onclick: move |_| replacing.set(true), Icon { name: "upload", size: 14 } "Replace file"
                    }
                    if editable {
                        button { r#type: "button", disabled: busy || !dirty(), onclick: move |_| state.revert(), "Revert" }
                        button { r#type: "button", class: "primary", title: "Save (Ctrl+S)", disabled: busy || !dirty(),
                            onclick: move |_| save_current(), if busy { "Saving…" } else { "Save" }
                        }
                    }
                }
            }
            Notice { message: (state.error)() }
            ConflictNotice { state, onreload: move |_| reloading.set(true), onoverwrite: move |_| overwrite.set(true) }
            Meta { asset: asset.clone(), usage: rows.as_deref().map(usage_summary) }
            if editable {
                CodeEditor { label: asset.filename.clone(), id: "asset-text", value: state.draft, syntax: (state.syntax)(),
                    show_label: false, fill: true, gutter: true, baseline, status: true,
                    status_start: rsx! { StripStart { state } },
                    status_end: rsx! { StripEnd { state, dirty: dirty() } },
                }
            } else {
                div { class: "asset-not-text", id: "asset-not-text",
                    span { class: "empty-mark", Icon { name: "assets", size: 26 } }
                    div { strong { "Not editable as text" } p { class: "small muted", "{not_editable_note(reason)}" } }
                }
            }
            crate::credential_usage::CredentialUsage { usage: credential_usage }
            if let Some(rows) = rows { UsedBy { rows } }
        }
        if replacing() {
            ReplaceFile { asset: asset.clone(), onclose: move |_| replacing.set(false),
                onsaved: move |_| { replacing.set(false); state.reload(); } }
        }
        if reloading() {
            Confirm { title: "Discard your draft?", label: "Reload",
                description: format!("Reloading shows the newer version of {} and discards your draft.", asset.alias),
                onclose: move |_| reloading.set(false),
                onconfirm: move |_| {
                    reloading.set(false);
                    if let Some(latest) = (state.conflict)() { state.apply(latest); }
                },
            }
        }
        if overwrite() {
            Confirm { title: "Overwrite the newer version?", label: "Overwrite",
                description: format!("Saving replaces the changes made to {} since you opened it with your draft.", asset.alias),
                onclose: move |_| overwrite.set(false),
                onconfirm: move |_| {
                    overwrite.set(false);
                    if let Some(latest) = (state.conflict)() { save(latest.asset.sha256); }
                },
            }
        }
        if let Some(target) = leaving() {
            Confirm { title: "Discard unsaved changes?", label: "Discard changes",
                description: format!("{} has unsaved edits. Leaving this page discards them.", asset.alias),
                onclose: move |_| leaving.set(None),
                onconfirm: move |_| { leaving.set(None); leave(&target); },
            }
        }
    }
}

/// Filename, size, short sha256, update time and how many VMs use the asset.
#[component]
fn Meta(asset: FileAsset, usage: Option<String>) -> Element {
    rsx! {
        div { class: "vm-meta",
            span { class: "mono", "{asset.filename}" }
            span { "{size(asset.size_bytes)}" }
            span { title: "{asset.sha256}", "sha256 " span { class: "mono", "{short_sha(&asset.sha256)}" } }
            span { "Updated {timestamp(&asset.updated_at.into())}" }
            if let Some(usage) = usage { span { "{usage}" } }
        }
    }
}
