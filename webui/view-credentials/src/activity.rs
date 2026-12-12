use crate::{
    CredentialPicker,
    common::{self, Tabs},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::{CatalogHeading, CatalogTable};
use firemage_webui_provider_api::{encode, timestamp};
use firemage_webui_routes::CredentialsTab;
use firemage_wire::{IdentityEvent, Page};

#[component]
pub fn Activity(#[props(default)] selected: String) -> Element {
    let mut refresh = use_signal(|| 0u64);
    let expanded = use_signal(String::new);
    let mut identity = use_signal(|| selected);
    let mut vm = use_signal(String::new);
    let mut outcome = use_signal(String::new);
    let pagination = use_pagination(format!("{}:{}:{}", identity(), vm(), outcome()));
    let rows = use_resource(move || {
        let _ = refresh();
        let page = *pagination.state.read();
        let mut path = format!(
            "/v1/identity-events/page?page={}&per_page={}",
            page.page, page.size
        );
        for (name, value) in [
            ("identity_id", identity()),
            ("vm_id", vm()),
            ("outcome", outcome()),
        ] {
            if !value.is_empty() {
                path.push_str(&format!("&{name}={}", encode(&value)));
            }
        }
        async move { common::fetch::<Page<IdentityEvent>>(&path).await }
    });
    let result = rows.read().clone();
    rsx! {
        CatalogHeading { eyebrow: "ACCESS", title: "Credentials", refresh_label: "Refresh credential activity", onrefresh: move |_|refresh += 1, oncreate: None }
        Tabs { active: CredentialsTab::Activity }
        div { class: "form-grid",
            CredentialPicker { id: "activity-identity", label: "Credential", endpoint: "/v1/identities/page", value: identity(), onchange: move |id|identity.set(id) }
            CredentialPicker { id: "activity-vm", label: "VM", endpoint: "/v1/vms/page", value: vm(), onchange: move |id|vm.set(id) }
            label { class: "field", span { "Outcome" } select { value: outcome(), onchange: move |event|outcome.set(event.value()),
                option { value: "", selected: outcome().is_empty(), "All outcomes" } option { value: "allowed", selected: outcome() == "allowed", "Allowed" } option { value: "denied", selected: outcome() == "denied", "Denied" } option { value: "failed", selected: outcome() == "failed", "Failed" }
            } }
        }
        match result {
            Some(Ok(page)) => rsx! {
                if page.items.is_empty() { Empty { title: "No matching credential activity", description: "Credential operations and denial reasons appear here." } }
                else { CatalogTable { headers: &["Time", "Credential / VM", "Action", "Outcome", "Message"],
                    for row in page.items { EventRow { key: "{row.id}", row, expanded } }
                } }
                Pager { pagination, total: page.total as usize, resource_total: page.resource_total as usize, busy: rows.pending() }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            None => rsx! { p { "Loading credential activity…" } },
        }
    }
}

#[component]
fn EventRow(row: IdentityEvent, mut expanded: Signal<String>) -> Element {
    let open = expanded() == row.id;
    let id = row.id.clone();
    let details_id = format!("credential-event-{}", row.id);
    let toggle =
        EventHandler::new(move |()| expanded.set(if open { String::new() } else { id.clone() }));
    rsx! {
        tr { class: if open { "vm-row selected" } else { "vm-row" }, onclick: move |_| toggle.call(()),
            td { class: "small", {timestamp(&row.occurred_at.into())} }
            td { r#"{row.identity_alias.as_deref().unwrap_or("Server trust")}"#
                if let Some(vm) = &row.vm_id { div { Link { to: format!("/vms/{vm}/credentials"), class: "mono small",
                    onclick: move |event: MouseEvent| event.stop_propagation(), "{vm}" } } }
            }
            td { "{row.action}" } td { "{row.outcome}" } td { "{row.message}" }
            td { class: "vm-row-chevron",
                RowDisclosure { open, label: "Toggle activity details", controls: details_id.clone(),
                    onclick: move |_| toggle.call(())
                }
            }
        }
        if open { tr { class: "mount-detail-row", td { colspan: "6",
            section { id: details_id.clone(), class: "credential-event-details", "aria-label": "Activity details",
                dl { class: "key-values",
                    dt { "Reason" } dd { "{row.reason}" }
                    dt { "Actor" } dd { {row.actor_id.as_deref().unwrap_or("System")} }
                    if let Some(required) = row.require_host_bound { dt { "Host-bound SSH" } dd { if required { "Required" } else { "Off" } } }
                    dt { "Generation" } dd { "{row.generation}" }
                    dt { "Duration" } dd { "{row.duration_ms} ms" }
                    dt { "Repeated" } dd { "{row.repeated}" }
                    dt { "Destination verified" } dd { if row.destination_verified { "Yes" } else { "No" } }
                    if let Some(user) = row.remote_user { dt { "Remote user" } dd { "{user}" } }
                }
                if let Some(key) = row.host_fingerprint {
                    dl { class: "key-values credential-event-fingerprint",
                        dt { "Host fingerprint" } dd { class: "mono small", "{key}" }
                    }
                }
            }
        } } }
    }
}
