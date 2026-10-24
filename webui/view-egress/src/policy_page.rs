use crate::{
    catalog_model, model,
    policy_sections::{self, IDENTITY, TLS, TUNNELS},
    proxy_page::ProxyPage,
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Field};
use firemage_webui_component_layout::{
    AccessRequired, Crumb, FormActions, FormHeading, FormPage, FormSection, reveal,
};
use firemage_webui_component_layout::{DraftLeaveConfirm, use_draft_guard};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

/// Create/Edit policy page. `selecting` marks the subpage opened from a VM draft; its breadcrumb
/// returns to that draft.
#[component]
pub fn PolicyEditor(
    #[props(default)] value: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<Value>,
    #[props(default)] selecting: bool,
) -> Element {
    let auth = use_auth();
    let alias = use_signal(|| text(&value, "alias"));
    let draft = use_signal(|| model::Draft::new(&value["policy"]));
    let ca = use_signal(|| text(&value["policy"]["http"], "upstream_ca_pem"));
    let original_draft = use_hook(move || (alias(), draft(), ca()));
    let dirty = use_memo(move || (alias(), draft(), ca()) != original_draft);
    let guard = use_draft_guard(dirty, onclose);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut proxy_editor = use_signal(|| None::<crate::upstream::Target>);
    let mut proxies = use_resource(|| async { get("/v1/egress/proxies").await });
    // The proxy subpage keeps this page mounted but hidden; focus moves to its alias, then back
    // to the row's select when it closes.
    let mut returning = use_signal(|| None::<crate::upstream::Target>);
    use_effect(move || match proxy_editor() {
        Some(_) => reveal("proxy-alias"),
        None => {
            if let Some(target) = *returning.peek() {
                reveal(&format!("{}-route", target.dom_id()));
            }
        }
    });
    let mut close_proxy = move |target| {
        proxy_editor.set(None);
        returning.set(Some(target));
    };
    let existing = value["id"].is_string();
    let stored = existing.then(|| text(&value, "alias"));
    let count = catalog_model::usage(&value, "vm");
    let live = catalog_model::running(&value);
    let owner = value["owner_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| text(&auth.session.read()["user"], "id"));
    let can_create_proxy = owner == text(&auth.session.read()["user"], "id");
    use_context_provider(|| crate::upstream::Controls {
        owner,
        can_create_proxy,
        editor: proxy_editor,
        options: proxies,
    });
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "an egress policy", href: "#egress/policies", page: "Egress" } };
    }
    let heading = FormHeading {
        crumbs: vec![Crumb::link(
            if selecting {
                "Back to VM draft"
            } else {
                "Egress policies"
            },
            "#egress/policies",
        )],
        current: if existing { "Edit" } else { "Create" }.into(),
        title: if existing {
            "Edit egress policy"
        } else {
            "Create egress policy"
        }
        .into(),
    };
    let submit = if busy() {
        "Applying…".into()
    } else if existing && live > 0 {
        format!("Save and apply to {live} live VMs")
    } else if existing {
        "Save policy".into()
    } else if selecting {
        "Create and select".into()
    } else {
        "Create policy".into()
    };
    let actions = FormActions {
        hint: "All unmatched destinations are denied.".into(),
        submit,
        busy: busy(),
        blocked: false,
    };
    let impact = if existing && count > 0 {
        rsx! { p { class: "notice", "Updates {count} associated VMs, including {live} running or paused. Existing egress connections close so new rules take effect. Guest programs reconnect." } }
    } else if selecting {
        rsx! { p { class: "small muted", "Creates a reusable policy and selects it in your VM draft. It remains available if you cancel VM creation." } }
    } else {
        rsx! {}
    };
    rsx! {
        DraftLeaveConfirm { guard, name: "Egress policy" }
        style { {include_str!("catalog.css")} }
        if let Some(target) = proxy_editor() {
            ProxyPage { selecting: true,
                onclose: move |_| close_proxy(target),
                onsaved: move |proxy: Value| {
                    crate::upstream::select(draft, target, text(&proxy, "id"));
                    proxies.restart();
                    close_proxy(target);
                }
            }
        }
        FormPage { class: "egress-editor-page", heading, error, actions, hidden: proxy_editor().is_some(),
            onback: move |_| guard.close(),
            sections: policy_sections::SECTIONS.to_vec(),
            index_label: "Policy configuration sections",
            disabled: busy(),
            oncancel: move |_| guard.close(),
            onsubmit: move |_| {
                if busy() { return; }
                let body = draft.read().policy().and_then(|policy| catalog_model::policy_input(&alias(), policy, &ca(), existing.then(|| text(&value, "alias")).as_deref()));
                let mut body = match body { Ok(v) => v, Err(message) => { error.set(message); return; } };
                let path = if existing { body["revision"] = value["revision"].clone(); format!("/v1/egress/policies/{}", encode(&text(&value, "id"))) } else { "/v1/egress/policies".into() };
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request(if existing { "PUT" } else { "POST" }, &path, Some(body), &auth.csrf()).await {
                        Ok(saved) => { guard.saved(); onsaved.call(saved); }, Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
            impact,
            FormSection { spec: IDENTITY, summary: alias(),
                Field { label: "Alias", id: "policy-alias", value: alias, required: true, placeholder: "model-review" }
                AliasHint { kind: "egress policy alias", value: alias().trim().to_owned(), previous: stored,
                    hint: "Letters, digits and dashes. Unique within the owner account. VMs keep their reference when the alias changes." }
            }
            policy_sections::HttpSection { draft }
            policy_sections::SocksSection { draft }
            FormSection { spec: TUNNELS, summary: format!("{} tunnels",draft.read().tunnels.len()), policy_sections::Tunnels { draft } }
            FormSection { spec: TLS, summary: if ca().is_empty() { "System trust" } else { "Custom certificates" }, policy_sections::Tls { ca } }
        }
    }
}
