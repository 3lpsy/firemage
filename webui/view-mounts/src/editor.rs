use crate::{
    fields::{self, LIMITS, PERMISSIONS, SOURCE, SYNCHRONIZATION},
    model::MountForm,
    source::SourceFields,
};
use dioxus::prelude::*;
use firemage_webui_component_layout::{Crumb, FormActions, FormHeading, FormPage, FormSection};
use firemage_webui_component_layout::{DraftLeaveConfirm, use_draft_guard};
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

/// Create/Edit mount page; an edit keeps the definition's revision and source identity.
#[component]
pub fn MountEditor(
    initial: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let form = use_signal(|| MountForm::new(&initial));
    let original_draft = use_hook(&*form);
    let dirty = use_memo(move || form() != original_draft);
    let guard = use_draft_guard(dirty, onclose);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let original = initial["id"].as_str().map(str::to_owned);
    let revision = initial["revision"].as_u64().unwrap_or_default();
    let editing = original.is_some();
    let stored = editing.then(|| text(&initial, "name"));
    let previous = stored.clone();
    let heading = FormHeading {
        crumbs: if editing {
            vec![
                Crumb::link("Mounts", "/mounts"),
                Crumb::text(text(&initial, "name")),
            ]
        } else {
            vec![Crumb::link("Mounts", "/mounts")]
        },
        current: if editing { "Edit" } else { "Create" }.into(),
        title: if editing {
            "Edit mount"
        } else {
            "Create mount"
        }
        .into(),
    };
    let actions = FormActions {
        hint: if editing {
            "Source identity cannot change."
        } else {
            "Creates a mount. Attach it from a VM form."
        }
        .into(),
        submit: if busy() {
            "Saving…"
        } else if editing {
            "Save mount"
        } else {
            "Create mount"
        }
        .into(),
        busy: busy(),
        blocked: false,
    };
    let owner = initial["owner_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| text(&auth.session.read()["user"], "id"));
    let draft = form();
    rsx! {
        DraftLeaveConfirm { guard, name: "Mount" }
        FormPage { class: "mount-editor", heading, error, actions,
            sections: fields::SECTIONS.to_vec(),
            index_label: "Mount configuration sections",
            disabled: busy(),
            oncancel: move |_| guard.close(),
            onsubmit: move |_| {
                if busy() { return; }
                let definition = match form().definition(stored.as_deref()) { Ok(value) => value, Err(message) => { error.set(message); return; } };
                let mut body = match serde_json::to_value(definition) { Ok(value) => value, Err(e) => { error.set(e.to_string()); return; } };
                if editing { body["revision"] = revision.into(); }
                let path = original.as_ref().map(|id| format!("/v1/mounts/{}", encode(id))).unwrap_or("/v1/mounts".into());
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request(if editing { "PUT" } else { "POST" }, &path, Some(body), &auth.csrf()).await {
                        Ok(_) => { guard.saved(); onsaved.call(()); }, Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
            FormSection { spec: SOURCE, summary: draft.source_summary(), SourceFields { form, editing, previous, owner } }
            FormSection { spec: SYNCHRONIZATION, summary: draft.synchronization_summary(), fields::Synchronization { form } }
            FormSection { spec: PERMISSIONS, summary: draft.permissions_summary(), fields::Permissions { form } }
            FormSection { spec: LIMITS, summary: draft.limits_summary(), fields::Limits { form } }
        }
    }
}
