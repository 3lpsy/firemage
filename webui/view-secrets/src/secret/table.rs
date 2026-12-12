use crate::route::{self, SecretsTab};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Empty, Info, Notice, Pager, use_pagination};
use firemage_webui_component_layout::{CatalogNote, CatalogRow, CatalogTable, is_search_match};
use firemage_webui_provider_api::timestamp;
use firemage_wire::SecretMetadata;

/// Secrets tab list: name links and update times, with the write-only note.
#[component]
pub fn SecretList(
    rows: Option<Result<Vec<SecretMetadata>, String>>,
    search: String,
    selected: String,
    details: Element,
) -> Element {
    let pagination = use_pagination(search.clone());
    let list = match rows {
        Some(Ok(rows)) if rows.is_empty() => rsx! {
            Empty { title: "No secrets", description: "Add a named credential to use it in a VM’s environment or egress policy." }
        },
        Some(Ok(rows)) => {
            let total = rows.len();
            let filtered = rows
                .into_iter()
                .filter(|row| is_search_match(&search, &row.name))
                .collect::<Vec<_>>();
            rsx! {
                CatalogTable { headers: &["Name", "Source", "Status", "Updated"],
                    for row in pagination.slice(&filtered).iter().cloned() {
                        {
                            let open = row.name == selected;
                            let name = row.name.clone();
                            rsx! {
                                CatalogRow { key: "{row.name}", label: row.name.clone(), href: route::href(SecretsTab::Secrets, &row.name), open,
                                    toggle_title: "Toggle secret details",
                                    ontoggle: move |_| route::navigate(SecretsTab::Secrets, (!open).then_some(name.as_str())),
                                    td { if matches!(row.source, firemage_wire::SecretSource::Stored) { "Stored" } else { "Vault KV" } }
                                    td { "{super::status::status_label(row.check.status)}" }
                                    td { "{timestamp(&row.updated_at.into())}" }
                                }
                                if open { tr { class: "mount-detail-row", td { colspan: "5", {details.clone()} } } }
                            }
                        }
                    }
                }
                if !selected.is_empty() && !pagination.slice(&filtered).iter().any(|row| row.name == selected) {
                    {details.clone()}
                }
                Pager { pagination, total: filtered.len(), resource_total: total }
            }
        }
        Some(Err(message)) => rsx! { Notice { message } },
        None => rsx! { p { class: "muted", "Loading secrets…" } },
    };
    rsx! {
        {list}
        CatalogNote { text: "Values are write-only. VM definitions store secret names, never their values.",
            Info { title: "Secrets and guest access",
                p { "Each account owns its secrets. Create a secret once and refer to its name in a VM environment variable, HTTP header, request signature, or upstream proxy credential." }
                p { "Proxy credentials stay on the host and are added after a request passes the VM’s policy. Environment secrets are delivered to the guest, so guest processes can read them. Replacing a secret never reveals its previous value." }
            }
        }
    }
}
