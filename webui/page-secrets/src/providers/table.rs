use crate::references::{source_detail, source_label};
use crate::route::{self, SecretsTab};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Empty, Info, Notice, Pager, use_pagination};
use firemage_webui_component_layout::{CatalogNote, CatalogRow, CatalogTable, is_search_match};
use firemage_wire::CredentialProvider;

/// Credential providers tab list: name links, source and referenced secrets or profile.
#[component]
pub fn ProviderList(
    rows: Option<Result<Vec<CredentialProvider>, String>>,
    search: String,
    selected: String,
    details: Element,
) -> Element {
    let pagination = use_pagination(search.clone());
    let list = match rows {
        Some(Ok(rows)) if rows.is_empty() => rsx! {
            Empty { title: "No credential providers", description: "Create a provider from named secrets or an authorized EC2 instance profile to use object storage mounts." }
        },
        Some(Ok(rows)) => {
            let total = rows.len();
            let filtered = rows
                .into_iter()
                .filter(|row| is_search_match(&search, &row.input.name))
                .collect::<Vec<_>>();
            rsx! {
                CatalogTable { headers: &["Name", "Source", "References"],
                    for row in pagination.slice(&filtered).iter().cloned() {
                        {
                            let open = row.id == selected;
                            let id = row.id.clone();
                            rsx! {
                                CatalogRow { key: "{row.id}", label: row.input.name.clone(), href: route::href(SecretsTab::Providers, &row.id), open,
                                    toggle_title: "Toggle credential provider details",
                                    ontoggle: move |_| route::navigate(SecretsTab::Providers, (!open).then_some(id.as_str())),
                                    td { "{source_label(&row.input.source)}" }
                                    td { "{source_detail(&row.input.source)}" }
                                }
                                if open { tr { class: "mount-detail-row", td { colspan: "4", {details.clone()} } } }
                            }
                        }
                    }
                }
                if !selected.is_empty() && !pagination.slice(&filtered).iter().any(|row| row.id == selected) {
                    {details.clone()}
                }
                Pager { pagination, total: filtered.len(), resource_total: total }
            }
        }
        Some(Err(message)) => rsx! { Notice { message } },
        None => rsx! { p { class: "muted", "Loading credential providers…" } },
    };
    rsx! {
        {list}
        CatalogNote { text: "Mount credentials resolve on the host and never reach a VM.",
            Info { title: "Object storage credentials",
                p { "Object storage credentials resolve on the host. Providers refer to named secrets or an authorized EC2 instance profile. Credential values never reach a VM." }
                p { "Object storage requests use the mount's upstream proxy. EC2 metadata requests stay on the server's local metadata connection." }
            }
        }
    }
}
