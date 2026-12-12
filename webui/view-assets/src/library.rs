use crate::{editor, replace, text, upload};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{AssetSourceKind, FileAsset};

/// The owner's assets with search, VM counts and administrator actions.
#[component]
pub fn Library() -> Element {
    let auth = use_auth();
    let mut remote_replace = use_signal(|| None::<FileAsset>);
    let mut configuring = use_signal(|| None::<FileAsset>);
    let mut refreshing = use_signal(|| None::<String>);
    let mut adding = use_signal(|| false);
    let mut search = use_signal(String::new);
    let pagination = use_pagination(search());
    let mut refresh = use_signal(|| 0u32);
    let discovered = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(None::<u32>)));
    let mut rows = use_resource(move || {
        let page = *pagination.state.read();
        let revision = refresh();
        // Discovery runs once per refresh, counted when sent: the server serializes it, so a restart per keystroke
        // must only re-query. A failed load asks again.
        let discover = discovered.replace(Some(revision)) != Some(revision);
        let discovered = discovered.clone();
        let path = format!(
            "/v1/assets/page?page={}&per_page={}&search={}&refresh={discover}",
            page.page,
            page.size,
            encode(&search())
        );
        async move {
            let page = get(&path).await.and_then(|value| {
                serde_json::from_value::<firemage_wire::Page<FileAsset>>(value)
                    .map_err(|error| format!("Could not read assets: {error}"))
            });
            if page.is_err() && discover {
                discovered.set(None);
            }
            page
        }
    });
    let mut editing = use_signal(|| None::<FileAsset>);
    let mut replacing = use_signal(|| None::<FileAsset>);
    let mut deleting = use_signal(|| None::<FileAsset>);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! {
        div { class: "heading",
            div {
                div { class: "eyebrow", "STORAGE" }
                h1 { "Assets" }
            }
            div { class: "actions",
                button { class: "icon-button", title: "Refresh assets", "aria-label": "Refresh assets", onclick: move |_| refresh += 1, Icon { name: "refresh", size: 16 } }
                if auth.is_admin() {
                    button { class: "primary", onclick: move |_| adding.set(true), "+ Add asset" }
                }
            }
        }
        Notice { message: error() }
        div { class: "toolbar",
            input { id: "asset-search", r#type: "search", "aria-label": "Search assets", placeholder: "Search alias or filename", value: "{search}", oninput: move |event| search.set(event.value()) }
        }
        match rows.read().as_ref() {
            Some(Ok(page)) => {
                let query = search().to_lowercase();
                let filtered: Vec<_> = page.items.iter().collect();
                rsx! {
                    if filtered.is_empty() {
                        Empty { title: if query.is_empty() { "No assets yet" } else { "No matching assets" }, description: if query.is_empty() { "Add a file with an alias to attach it to your VMs." } else { "Try another alias or filename." } }
                    } else {
                        table { class: "kernel-table",
                            thead { tr { th { "ALIAS" } th { "FILE" } th { "SOURCE" } th { "SIZE" } th { "VMs" } th { "aria-label": "Actions" } } }
                            tbody {
                                for asset in filtered.iter().copied() {
                                    tr { key: "{asset.id}",
                                        td { "{asset.alias}" }
                                        td { class: "mono", "{asset.filename}" }
                                        td { match asset.source_kind {
                                            AssetSourceKind::Uploaded => rsx! { "Upload" },
                                            AssetSourceKind::Url => rsx! { "Remote URL" },
                                            AssetSourceKind::Git => rsx! { "Git" if let Some(commit) = &asset.resolved_commit { span { class: "small mono", title: commit.clone(), " · {commit.get(..8).unwrap_or(commit)}" } } },
                                        } }
                                        td { class: "mono", {size(asset.size_bytes)} }
                                        td { "{asset.vm_count}" }
                                        td {
                                            if auth.is_admin() {
                                                div { class: "actions end",
                                                    if asset.source_kind != AssetSourceKind::Uploaded {
                                                        button { disabled: busy() || refreshing().is_some(), title: "Fetch the configured source now. A pinned checksum or commit stays pinned.",
                                                            onclick: { let id = asset.id.clone(); move |_| {
                                                                let id = id.clone(); let path = format!("/v1/assets/{}/refresh", encode(&id));
                                                                refreshing.set(Some(id)); error.set(String::new());
                                                                spawn(async move {
                                                                    match request("POST", &path, None, &auth.csrf()).await { Ok(_) => rows.restart(), Err(message) => error.set(message) }
                                                                    refreshing.set(None);
                                                                });
                                                            } },
                                                            if refreshing().as_ref() == Some(&asset.id) { "Fetching…" }
                                                            else if asset.source_kind == AssetSourceKind::Git { "Pull latest" }
                                                            else { "Redownload" }
                                                        }
                                                        button { disabled: busy() || refreshing().is_some(), onclick: { let asset = asset.clone(); move |_| configuring.set(Some(asset.clone())) }, "Configure" }
                                                    }
                                                    if text::is_text_candidate(asset) {
                                                        button { disabled: busy(), title: "Edit the text of this asset", onclick: { let id = asset.id.clone(); move |_| firemage_webui_routes::navigate_asset(&encode(&id)) }, Icon { name: "edit", size: 14 } "Edit" }
                                                    }
                                                    button { disabled: busy(), onclick: { let asset = asset.clone(); move |_| editing.set(Some(asset.clone())) }, "Edit alias" }
                                                    if asset.source_kind != AssetSourceKind::Git {
                                                        button { disabled: busy(), title: "Upload new contents for this asset", onclick: { let asset = asset.clone(); move |_| replacing.set(Some(asset.clone())) }, Icon { name: "upload", size: 14 } "Replace file" }
                                                        button { disabled: busy(), onclick: {let asset=asset.clone(); move |_| remote_replace.set(Some(asset.clone()))}, "Replace from URL" }
                                                    }
                                                    button { class: "danger subtle", disabled: busy() || asset.vm_count > 0,
                                                        title: if asset.vm_count > 0 { format!("Detach from {} VM(s) before deleting", asset.vm_count) } else { "Remove asset from disk".into() },
                                                        onclick: { let asset = asset.clone(); move |_| deleting.set(Some(asset.clone())) }, "Delete"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        p { class: "small muted", "Assets attached to a VM cannot be deleted. Public assets pinned by credentials or server trust cannot be replaced or deleted. Import replacement certificates through Credentials." }
                    }
                    Pager { pagination, total: page.total as usize, resource_total: page.resource_total as usize, busy: rows.pending(), label: "Asset pages" }
                }
            },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            None => rsx! { p { role: "status", "Loading assets…" } },
        }
        if adding() && auth.is_admin() {
            upload::AddAsset { onclose: move |_| adding.set(false), onsaved: move |_| { adding.set(false); rows.restart(); } }
        }
        if let Some(asset) = editing() {
            editor::AliasEditor { asset, onclose: move |_| editing.set(None), onsaved: move |_| { editing.set(None); rows.restart(); } }
        }
        if let Some(asset) = configuring() {
            crate::source::SourceEditor { asset, onclose: move |_| configuring.set(None), onsaved: move |_| { configuring.set(None); rows.restart(); } }
        }
        if let Some(asset) = remote_replace() { crate::remote_replace::RemoteReplace { asset, onclose: move |_| remote_replace.set(None), onsaved: move |_| {remote_replace.set(None);rows.restart();} } }
        if let Some(asset) = replacing() {
            replace::ReplaceFile { asset, onclose: move |_| replacing.set(None), onsaved: move |_| { replacing.set(None); rows.restart(); } }
        }
        if let Some(asset) = deleting() {
            Confirm { title: "Delete asset?", description: format!("Permanently remove {} ({}) from the asset library?", asset.alias, asset.filename), label: "Delete asset", onclose: move |_| deleting.set(None),
                onconfirm: move |_| {
                    let path = format!("/v1/assets/{}", encode(&asset.id));
                    deleting.set(None); busy.set(true); error.set(String::new());
                    spawn(async move {
                        match request("DELETE", &path, None, &auth.csrf()).await {
                            Ok(_) => rows.restart(), Err(message) => { error.set(message); rows.restart(); },
                        }
                        busy.set(false);
                    });
                }
            }
        }
    }
}
