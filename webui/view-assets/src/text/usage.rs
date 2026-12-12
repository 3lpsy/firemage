use super::model::{Role, Usage, state_label, usage_summary};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, Status, use_pagination};
use firemage_webui_provider_api::encode;

/// Collapsed list of the VMs that use the asset and how.
#[component]
pub fn UsedBy(rows: Vec<Usage>) -> Element {
    let pagination = use_pagination(String::new());
    rsx! {
        details { class: "asset-usage", id: "asset-usage",
            summary { "Used by" span { "{usage_summary(&rows)}" } }
            if rows.is_empty() {
                p { class: "small muted", "No VMs use this asset." }
            } else {
                table { class: "asset-usage-table",
                    thead { tr { th { "VM" } th { "State" } th { "Role" } } }
                    tbody {
                        for (index, row) in pagination.slice(&rows).iter().cloned().enumerate() {
                            tr { key: "{index}",
                                td { Link { to: format!("/vms/{}/overview", encode(&row.vm_id)), "{row.name}" } }
                                td { Status { value: state_label(row.state) } }
                                match row.role {
                                    Role::Userdata => rsx! { td { "Userdata" } },
                                    Role::Destination(path) => rsx! { td { class: "mono", "{path}" } },
                                }
                            }
                        }
                    }
                }
                Pager { pagination, total: rows.len(), label: "Asset usage pages" }
            }
        }
    }
}
