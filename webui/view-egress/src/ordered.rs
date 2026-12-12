use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Icon, IconButton, Modal, Notice, ResourceSelect, SectionHeading,
};
use firemage_webui_provider_api::{get, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn OrderedPolicies(
    value: Vec<String>,
    owner: String,
    onchange: EventHandler<Vec<String>>,
    oncreate: Option<EventHandler<()>>,
    toolbar: Option<Element>,
    onrefresh: Option<EventHandler<()>>,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
) -> Element {
    let auth = use_auth();
    let can_create = owner == text(&auth.session.read()["user"], "id");
    let mut catalog = use_resource(|| async { get("/v1/egress/policies").await });
    let mut adding = use_signal(|| false);
    let mut choice = use_signal(String::new);
    let rows = catalog
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| text(row, "owner_id") == owner)
        .collect::<Vec<_>>();
    let choices: Vec<_> = rows
        .iter()
        .filter(|row| !value.contains(&text(row, "id")))
        .map(|row| (text(row, "id"), text(row, "alias")))
        .collect();
    let can_add = value.len() < 32 && !choices.is_empty() && !disabled;
    let append = value.clone();
    rsx! {
        style { {include_str!("catalog.css")} }
        SectionHeading { title: "Policy", help: rsx! {
            p { "Policy and listener changes apply immediately and close existing egress connections. Guest environment variables update on the next boot." }
            p { "Explicit denies win. The first matching allow supplies the connection and credentials. Policies apply in the displayed order." }
            p { "HTTP rules inspect HTTP requests. SOCKS rules allow TCP or UDP destinations. Tunnels expose fixed TCP destinations." }
        },
            if !readonly {
                if let Some(oncreate) = oncreate {
                    button { r#type: "button", disabled, onclick: move |_| oncreate.call(()), "Create policy" }
                } else if can_create { Link { class: "button subtle", to: "/egress/policies/new", "Create policy" } }
                {toolbar}
            }
            IconButton { icon: "refresh", label: if onrefresh.is_some() { "Refresh egress" } else { "Refresh policies" },
                onclick: move |_| { catalog.restart(); if let Some(onrefresh) = onrefresh { onrefresh.call(()); } }
            }
            if !readonly {
                IconButton { icon: "plus", label: "Add policy", disabled: !can_add,
                    onclick: move |_| { choice.set(String::new()); adding.set(true); }
                }
            }
        }
        div { class: "table-scroll",
            table { class: "compact-table egress-policy-order",
                thead { tr { th { "Order" } th { "Policy" } th { "Rules" } th { "Revision" } th { class: "row-actions-heading", "Actions" } } }
                tbody { for (index, id) in value.iter().enumerate() {
                    {
                        let row = rows.iter().find(|row| text(row,"id") == *id);
                        let label = row.map(|row|text(row,"alias")).unwrap_or_else(||format!("Unavailable policy {id}"));
                        let up = value.clone(); let down = value.clone(); let remove = value.clone();
                        rsx! { tr { key: "{id}",
                            td { "{index + 1}" }
                            td { strong { "{label}" } }
                            td { if let Some(row) = row { "{crate::catalog_model::policy_summary(row)}" } }
                            td { if let Some(row) = row { "{row[\"revision\"]}" } }
                            td { div { class: "actions",
                                a { class: "icon-button", href: "/egress/policies/{id}", title: "View {label}", "aria-label": "View {label}", target: "_blank", rel: "noopener", Icon { name: "external", size: 16 } }
                                if !readonly {
                                    IconButton { icon: "arrow-up", label: "Move {label} up", disabled: disabled || index == 0,
                                        onclick: move |_| { let mut next = up.clone(); if index > 0 { next.swap(index,index-1); onchange.call(next); } } }
                                    IconButton { icon: "arrow-down", label: "Move {label} down", disabled: disabled || index + 1 == value.len(),
                                        onclick: move |_| { let mut next = down.clone(); if index+1 < next.len() { next.swap(index,index+1); onchange.call(next); } } }
                                    IconButton { icon: "trash", label: "Remove {label}", disabled,
                                        onclick: move |_| { let mut next = remove.clone(); next.remove(index); onchange.call(next); } }
                                }
                            } }
                        } }
                    }
                } }
            }
        }
        if value.is_empty() { p { class: "small muted", "No policies attached." } }
        if adding() {
            Modal { title: "Add policy", onclose: move |_| adding.set(false),
                label { class: "field", r#for: "vm-egress-policy", span { "Policy" }
                    ResourceSelect { id: "vm-egress-policy", value: choice(), options: choices.clone(), placeholder: "Choose policy",
                        onchange: move |id: String| choice.set(id),
                    }
                }
                div { class: "actions",
                    button { r#type: "button", onclick: move |_| adding.set(false), "Cancel" }
                    button { r#type: "button", class: "primary", disabled: !can_add || !choices.iter().any(|(id,_)| *id == choice()),
                        onclick: move |_| { let id = choice(); if !id.is_empty() && !append.contains(&id) { let mut next = append.clone(); next.push(id); onchange.call(next); adding.set(false); } }, "Add policy" }
                }
            }
        }
        if let Some(Err(message)) = catalog.read().as_ref() { Notice { message: message.clone() } }
    }
}
