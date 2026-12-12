use crate::common::{self, CredentialStatus, Tabs, purpose_label};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::{CatalogHeading, CatalogRow, CatalogSearch, CatalogTable};
use firemage_webui_provider_api::{encode, timestamp};
use firemage_webui_routes::CredentialsTab;
use firemage_wire::{ManagedIdentity, Page};

#[component]
pub fn Keys(selected: String) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let mut refresh = use_signal(|| 0u64);
    let search = use_signal(String::new);
    let pagination = use_pagination(search());
    let mut adding = use_signal(|| false);
    let rows = use_resource(move || {
        let _ = refresh();
        let page = *pagination.state.read();
        let query = encode(&search());
        async move {
            common::fetch::<Page<ManagedIdentity>>(&format!(
                "/v1/identities/page?page={}&per_page={}&search={query}",
                page.page, page.size
            ))
            .await
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(15_000).await;
            if !rows.pending() {
                refresh += 1;
            }
        }
    });
    let result = rows.read().clone();
    let visible = result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .is_some_and(|p| p.items.iter().any(|r| r.id == selected));
    rsx! {
        section { class: "catalog-page",
            CatalogHeading { eyebrow: "ACCESS", title: "Credentials", refresh_label: "Refresh credentials", onrefresh: move |_| refresh += 1,
                create_label: "Add credential", oncreate: auth.is_admin().then(|| EventHandler::new(move |_| adding.set(true))) }
            Tabs { active: CredentialsTab::Keys }
            CatalogSearch { id: "credential-search", label: "Search credentials", placeholder: "Search keys and certificates", value: search }
            match result {
                Some(Ok(page)) => rsx! {
                    if page.items.is_empty() { Empty { title: "No matching credentials", description: "Import or generate a key, then grant access to a VM." } }
                    else { CatalogTable { headers: &["Name", "Use", "Status", "VMs", "Last used"],
                        for row in page.items {
                            { let open = row.id == selected; let id = row.id.clone(); rsx! {
                                CatalogRow { key: "{row.id}", label: row.alias, href: common::link("keys", &row.id), open,
                                    toggle_title: "Toggle credential details", ontoggle: move |_| common::toggle("keys", &id, open),
                                    td { "{purpose_label(row.purpose)}" } td { CredentialStatus { status: row.status } }
                                    td { "{row.vm_count}" } td { {row.last_used_at.map(|at| timestamp(&at.into())).unwrap_or_else(|| "Never".into())} }
                                }
                                if open { tr { class: "mount-detail-row", td { colspan: "6",
                                    super::details::Details { id: row.id, refresh: refresh(), onchanged: move |_| refresh += 1 }
                                } } }
                            } }
                        }
                    } }
                    Pager { pagination, total: page.total as usize, resource_total: page.resource_total as usize, busy: rows.pending() }
                },
                Some(Err(message)) => rsx! { Notice { message } },
                None => rsx! { p { role: "status", "Loading credentials…" } },
            }
            if !selected.is_empty() && !visible {
                super::details::Details { key: "{selected}", id: selected, refresh: refresh(), onchanged: move |_| refresh += 1 }
            }
            if adding() && auth.is_admin() { super::editor::KeyEditor { onclose: move |_| adding.set(false), onsaved: move |id: String| {
                adding.set(false); refresh += 1; common::toggle("keys", &id, false);
            } } }
        }
    }
}
