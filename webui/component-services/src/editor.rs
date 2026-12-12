use crate::{
    fields::{LimitFields, ListenerFields, MonitoringFields},
    form::ServiceForm,
    identity::IdentityFields,
    names::StoredNames,
    routes::RouteFields,
    sections::{LIMITS, LISTENER, MONITORING, ROUTES, TLS},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_layout::{Crumb, FormActions, FormHeading, FormPage, FormSection};
use firemage_webui_component_layout::{DraftLeaveConfirm, use_draft_guard};
use firemage_webui_provider_api::{encode, get, request};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

/// Create/Edit service map. `draft_vm` renders the dialog form used inside VM forms, where the
/// route VM comes from the draft and Enter never submits the VM form.
#[component]
pub fn ServiceEditor(
    initial: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<Value>,
    #[props(default)] draft_vm: bool,
) -> Element {
    let auth = use_auth();
    let form = use_signal(|| ServiceForm::new(&initial));
    let original_draft = use_hook(&*form);
    let dirty = use_memo(move || form() != original_draft);
    let guard = use_draft_guard(dirty, onclose);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let id = initial["id"].as_str().map(str::to_owned);
    let revision = initial["revision"].as_u64().unwrap_or_default();
    let editing = id.is_some();
    let stored = StoredNames::new(&initial);
    let names = stored.clone();
    let mut secrets = use_resource(|| async { get("/v1/secrets").await });
    let vms = use_resource(|| async { get("/v1/vms").await });
    let secret_rows = rows(&secrets);
    let owner = initial["owner_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            auth.session.read()["user"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        });
    let vm_rows: Vec<Value> = rows(&vms)
        .into_iter()
        .filter(|vm| {
            vm["owner_id"] == owner
                && vm["spec"]["network"].is_object()
                && !vm["spec"]["socket"].is_string()
        })
        .collect();
    let draft = form();
    let heading = (!draft_vm).then(|| FormHeading {
        crumbs: if editing {
            vec![
                Crumb::link("Services", "/services"),
                Crumb::text(initial["definition"]["alias"].as_str().unwrap_or_default()),
            ]
        } else {
            vec![Crumb::link("Services", "/services")]
        },
        current: if editing { "Edit" } else { "Create" }.into(),
        title: if editing {
            "Edit service map"
        } else {
            "Create service map"
        }
        .into(),
    });
    let actions = FormActions {
        hint: "Routes connect only to a running VM and never start a job.".into(),
        submit: if busy() {
            "Saving…"
        } else if editing {
            "Save service map"
        } else {
            "Create service map"
        }
        .into(),
        busy: busy(),
        blocked: false,
    };
    rsx! {
        DraftLeaveConfirm { guard, name: "Service map" }
        style{{crate::STYLE}}
        FormPage { class: "service-editor", heading, error, actions,
            sections: draft.sections(),
            index_label: "Service map sections",
            oncancel: move |_| guard.close(),
            onsubmit: move |_| {
                if busy() { return; }
                if let Err(message) = stored.ensure(&form()) { error.set(message); return; }
                let definition = match form().definition() { Ok(value) => value, Err(message) => { error.set(message); return; } };
                let mut body = json!({"definition": definition, "bindings": form().bindings()});
                if editing { body["revision"] = revision.into(); }
                let path = id.as_ref().map(|id| format!("/v1/service-maps/{}", encode(id))).unwrap_or_else(|| "/v1/service-maps".into());
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request(if editing { "PUT" } else { "POST" }, &path, Some(body), &auth.csrf()).await {
                        Ok(value) => { guard.saved(); onsaved.call(value); }, Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
            notices: rsx! {
                if let Some(Err(message)) = secrets.read().as_ref() { Notice { message: message.clone() } }
                if let Some(Err(message)) = vms.read().as_ref() { Notice { message: message.clone() } }
            },
            FormSection { spec: LISTENER, summary: draft.listener_summary(), ListenerFields { form, names: names.clone() } }
            if draft.is_tls_frontend() {
                FormSection { spec: TLS, summary: draft.tls_summary(),
                    IdentityFields { form, secrets: secret_rows.clone(), onrefresh: move |_| secrets.restart() }
                }
            }
            FormSection { spec: ROUTES, summary: draft.routes_summary(),
                RouteFields { form, names, vms: vm_rows, secrets: secret_rows, onrefresh: move |_| secrets.restart(), draft_vm }
            }
            FormSection { spec: MONITORING, summary: draft.monitoring_summary(), MonitoringFields { form } }
            FormSection { spec: LIMITS, summary: draft.limits_summary(), LimitFields { form } }
        }
    }
}

fn rows(resource: &Resource<Result<Value, String>>) -> Vec<Value> {
    resource
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}
