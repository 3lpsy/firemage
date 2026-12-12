use crate::common::{self, CredentialStatus, purpose_label};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, Pager, use_pagination};
use firemage_webui_provider_api::encode;
use firemage_wire::ManagedIdentity;

#[component]
pub fn Details(id: String, refresh: u64, onchanged: EventHandler<()>) -> Element {
    let row = use_resource(use_reactive((&id, &refresh), move |(id, _)| async move {
        common::fetch::<ManagedIdentity>(&format!("/v1/identities/{}", encode(&id))).await
    }));
    let result = row.read().clone();
    rsx! { section { class: "mount-detail", "aria-label": "Credential details",
        match result {
            Some(Ok(row)) if row.id == id => rsx! {
                h2 { "{row.alias}" }
                if let Some(message) = &row.status_detail { Notice { message: message.clone(), autoscroll: false } }
                dl { class: "key-values",
                    dt { "Use" } dd { "{purpose_label(row.purpose)}" }
                    dt { "Status" } dd { CredentialStatus { status: row.status } }
                    dt { "Algorithm" } dd { "{row.active.algorithm}" }
                    dt { "Fingerprint" } dd { class: "mono small", "{row.active.fingerprint}" }
                    dt { "Revision" } dd { "{row.active.revision}" }
                    dt { "Unlocking" } dd { if row.active.unlock_mode == firemage_wire::UnlockMode::Manual { "Manual, per VM" } else { "Automatic" } }
                    dt { "Description" } dd { "{row.description}" }
                }
                if let Some(cert) = &row.active.certificate {
                    details { summary { "Certificate" }
                        dl { class: "key-values",
                            dt { "Type" } dd { "{cert.kind}" } dt { "Subject" } dd { "{cert.subject}" }
                            dt { "Issuer" } dd { "{cert.issuer}" } dt { "Serial" } dd { "{cert.serial}" }
                            dt { "Valid from" } dd { {crate::validity::certificate_time(cert.valid_after, false)} }
                            dt { "Valid until" } dd { {crate::validity::certificate_time(cert.valid_before, true)} }
                            dt { "Principals" } dd { r#"{cert.principals.join(", ")}"# }
                            dt { "Critical options" } dd { r#"{cert.critical_options.join(", ")}"# }
                        }
                    }
                }
                if !row.active.public_material.is_empty() {
                    h3 { "Public material" }
                    for asset in &row.active.public_material {
                        p { a { href: "/v1/assets/{asset.asset_id}/content", download: true, "Download {asset.role}" }
                            span { class: "mono small", " · SHA256 {asset.sha256}" } }
                    }
                }
                if !row.reused_by.is_empty() { p { r#"This key is also used by: {row.reused_by.join(", ")}."# } }
                super::actions::KeyActions { row: row.clone(), onchanged }
                Usage { id: row.id, refresh }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            _ => rsx! { p { "Loading credential details…" } },
        }
    } }
}

#[component]
fn Usage(id: String, refresh: u64) -> Element {
    let pagination = use_pagination(id.clone());
    let rows = use_resource(use_reactive((&id, &refresh), move |(id, _)| async move {
        common::fetch::<Vec<firemage_wire::IdentityUsage>>(&format!(
            "/v1/identities/{}/usage",
            encode(&id)
        ))
        .await
    }));
    let result = rows.read().clone();
    rsx! { h3 { "VM access" }
        match result {
            Some(Ok(items)) => {
                rsx! {
                    if items.is_empty() { p { class: "muted", "No VM access granted." } }
                    else { table { thead { tr { th { "VM" } th { "Routing alias" } th { "Status" } th { "Host-bound SSH" } } }
                        tbody { for item in pagination.slice(&items) {
                            tr {
                                td { Link { to: format!("/vms/{}/credentials", item.vm_id), "{item.vm_name}" } }
                                td { "{item.binding.input.alias}" }
                                td { CredentialStatus { status: item.binding.status } }
                                td { if let Some(ssh) = &item.binding.input.ssh {
                                    if ssh.require_host_bound { "Host-bound required" } else { "Host-bound off" }
                                } else { "Not applicable" } }
                            }
                            if item.same_key_opt_out && item.binding.input.ssh.as_ref().is_some_and(|ssh| ssh.require_host_bound) {
                                tr { class: "mount-detail-row", td { colspan: "4", Notice { autoscroll: false, message: "This VM also has the same key through a binding with host-bound SSH off. That grant can authenticate without destination verification." } } }
                            }
                        } }
                    } }
                    Pager { pagination, total: items.len() }
                }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            None => rsx! { p { "Loading VM access…" } },
        }
    }
}
