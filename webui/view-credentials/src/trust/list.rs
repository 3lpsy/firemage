use crate::common::{self, Tabs};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::{CatalogHeading, CatalogRow, CatalogSearch, CatalogTable};
use firemage_webui_provider_api::{encode, request, timestamp};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::CredentialsTab;
use firemage_wire::{Page, ServerTrust, TrustConfiguration};

#[component]
pub fn Trust(selected: String) -> Element {
    let auth = use_auth();
    let mut refresh = use_signal(|| 0u64);
    let search = use_signal(String::new);
    let pagination = use_pagination(search());
    let mut adding = use_signal(|| false);
    let rows = use_resource(move || {
        let _ = refresh();
        let page = *pagination.state.read();
        let query = encode(&search());
        async move {
            common::fetch::<Page<ServerTrust>>(&format!(
                "/v1/server-trust/page?page={}&per_page={}&search={query}",
                page.page, page.size
            ))
            .await
        }
    });
    let result = rows.read().clone();
    let visible = result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .is_some_and(|p| p.items.iter().any(|r| r.id == selected));
    rsx! { section { class: "catalog-page",
        CatalogHeading { eyebrow: "ACCESS", title: "Credentials", refresh_label: "Refresh server trust", onrefresh: move |_| refresh += 1,
            create_label: "Add server trust", oncreate: auth.is_admin().then(|| EventHandler::new(move |_| adding.set(true))) }
        Tabs { active: CredentialsTab::Trust }
        CatalogSearch { id: "trust-search", label: "Search server trust", placeholder: "Search server trust", value: search }
        match result {
            Some(Ok(page)) => rsx! {
                if page.items.is_empty() { Empty { title: "No matching trust records", description: "Import a verified SSH host key or certificate authority, or enable trust on first use for an exact endpoint." } }
                else { CatalogTable { headers: &["Name", "Server", "Trust", "Status"],
                    for row in page.items {
                        { let open = row.id == selected; let id = row.id.clone(); rsx! {
                            CatalogRow { key: "{row.id}", label: row.alias, href: common::link("trust", &row.id), open,
                                toggle_title: "Toggle server trust details", ontoggle: move |_| common::toggle("trust", &id, open),
                                td { {endpoint(&row.configuration)} }
                                td { {mode(&row.configuration)} }
                                td { "{row.status}" }
                            }
                            if open { tr { class: "mount-detail-row", td { colspan: "5", TrustDetails { id: row.id, refresh: refresh(), onchanged: move |_| refresh += 1 } } } }
                        } }
                    }
                } }
                Pager { pagination, total: page.total as usize, resource_total: page.resource_total as usize, busy: rows.pending() }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            None => rsx! { p { "Loading server trust…" } },
        }
        if !selected.is_empty() && !visible { TrustDetails { id: selected, refresh: refresh(), onchanged: move |_| refresh += 1 } }
        if adding() && auth.is_admin() { super::editor::TrustEditor { onclose: move |_| adding.set(false), onsaved: move |id: String| {
            adding.set(false); refresh += 1; common::toggle("trust", &id, false);
        } } }
    } }
}
fn endpoint(config: &TrustConfiguration) -> String {
    match config {
        TrustConfiguration::Ssh { host, port, .. } => format!("{host}:{port}"),
        TrustConfiguration::Tls { .. } => "HTTPS server roots".into(),
    }
}
fn mode(config: &TrustConfiguration) -> &'static str {
    match config {
        TrustConfiguration::Ssh {
            mode: firemage_wire::SshTrustMode::Tofu,
            ..
        } => "Trust on first use",
        TrustConfiguration::Ssh { .. } => "Preapproved",
        TrustConfiguration::Tls {
            roots_mode: firemage_wire::TlsRootsMode::ProvidedOnly,
        } => "Provided roots only",
        TrustConfiguration::Tls { .. } => "System and provided roots",
    }
}

#[component]
fn TrustDetails(id: String, refresh: u64, onchanged: EventHandler<()>) -> Element {
    let row = use_resource(use_reactive((&id, &refresh), move |(id, _)| async move {
        common::fetch::<ServerTrust>(&format!("/v1/server-trust/{}", encode(&id))).await
    }));
    let auth = use_auth();
    let mut edit = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let result = row.read().clone();
    rsx! { section { class: "mount-detail", "aria-label": "Server trust details",
        Notice { message: error() }
        match result {
            Some(Ok(row)) if row.id == id => rsx! {
                if let Some(message) = &row.status_detail { Notice { message: message.clone() } }
                dl { class: "key-values",
                    dt { "Description" } dd { "{row.description}" }
                    dt { "Trusted fingerprints" } dd { class: "mono small", r#"{row.fingerprints.join("\n")}"# }
                    dt { "Observed fingerprint" } dd { class: "mono small", r#"{row.observed_fingerprint.as_deref().unwrap_or("Not observed")}"# }
                    dt { "Enrolled" } dd { {row.enrolled_at.map(|at| timestamp(&at.into())).unwrap_or_else(|| "Pending".into())} }
                    dt { "Last observed" } dd { {row.last_observed_at.map(|at| timestamp(&at.into())).unwrap_or_else(|| "Never".into())} }
                    dt { "Bindings" } dd { "{row.binding_count}" }
                }
                if let TrustConfiguration::Ssh {connection,..} = &row.configuration { ConnectionDetails {value:connection.clone()} }
                for asset in &row.public_material { p { a { href: "/v1/assets/{asset.asset_id}/content", download: true, "Download {asset.role}" } } }
                if auth.is_admin() { div { class: "actions",
                    button { disabled: busy(), onclick: move |_| edit.set(true), "Edit / replace trust" }
                    button { class: "danger subtle", disabled: busy() || row.binding_count > 0, onclick: move |_| deleting.set(true), "Delete" }
                }
                }
                if edit() && auth.is_admin() { super::editor::TrustEditor { row: row.clone(), onclose: move |_| edit.set(false), onsaved: move |_| { edit.set(false); onchanged.call(()); } } }
                if deleting() && auth.is_admin() { Confirm { title: "Delete server trust?", label: "Delete trust", description: "Referenced trust cannot be deleted. Remove its bindings first.",
                    onclose: move |_| deleting.set(false), onconfirm: move |_| {
                        if busy() { return; } busy.set(true); deleting.set(false);
                        let path = format!("/v1/server-trust/{}", encode(&id));
                        spawn(async move {
                            match request("DELETE", &path, None, &auth.csrf()).await {
                                Ok(_) => { common::toggle("trust", "", true); onchanged.call(()); }, Err(message) => error.set(message),
                            }
                            busy.set(false);
                        });
                    }
                } }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            _ => rsx! { p { "Loading trust details…" } },
        }
    } }
}
