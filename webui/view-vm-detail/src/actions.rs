use crate::action_state::ActionState;
use dioxus::prelude::*;
use firemage_webui_provider_api::{ApiError, encode, request_status};
use firemage_webui_provider_auth::{Auth, use_auth};
use firemage_webui_routes::{VmTab, navigate_vm_tab};
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) struct ActionContext {
    pub id: String,
    pub run: Option<String>,
    pub tab: VmTab,
    pub delete_snapshots: Signal<bool>,
    pub runs_refresh: Signal<u32>,
    pub onchanged: EventHandler<()>,
    pub onclose: EventHandler<()>,
}

pub(crate) struct VmActions {
    pub busy: Signal<bool>,
    pub interruptible: bool,
    pub message: String,
    pub submit: EventHandler<String>,
}

pub(crate) fn use_vm_actions(context: ActionContext) -> VmActions {
    let auth = use_auth();
    let mut state = use_signal(ActionState::default);
    let mut busy = use_signal(|| false);
    use_effect(use_reactive((&context.id,), move |(_,)| {
        state.write().begin();
        busy.set(false);
    }));
    let message = state.read().message();
    let interruptible = state.read().is_interruptible();
    let submit = EventHandler::new(move |action: String| {
        let Some(generation) = state.write().begin_action(&action) else {
            return;
        };
        let session_revision = auth.session_revision();
        busy.set(true);
        let ActionContext {
            id,
            run,
            tab,
            delete_snapshots,
            mut runs_refresh,
            onchanged,
            onclose,
        } = context.clone();
        spawn(async move {
            let result = send_action(&id, &action, run, delete_snapshots(), &auth.csrf()).await;
            if auth.session_revision() != session_revision {
                if state.write().finish(generation, &action, Ok(())) {
                    busy.set(false);
                }
                return;
            }
            let successful = result.is_ok();
            if !state
                .write()
                .finish(generation, &action, result.map(|_| ()))
            {
                return;
            }
            busy.set(false);
            onchanged.call(());
            if successful {
                runs_refresh += 1;
                if action == "delete" {
                    onclose.call(());
                } else if action == "delete-run" {
                    navigate_vm_tab(&id, tab, None);
                }
            } else if state.read().is_recovering(generation) {
                reconcile_action(
                    state,
                    generation,
                    &id,
                    &action,
                    onchanged,
                    auth,
                    session_revision,
                )
                .await;
            }
        });
    });
    VmActions {
        busy,
        interruptible,
        message,
        submit,
    }
}

async fn send_action(
    id: &str,
    action: &str,
    run: Option<String>,
    delete_snapshots: bool,
    csrf: &str,
) -> Result<Value, ApiError> {
    let id = encode(id);
    let (method, path, body) = match action {
        "delete" => (
            "DELETE",
            format!("/v1/vms/{id}?delete_snapshots={delete_snapshots}"),
            None,
        ),
        "delete-run" => (
            "POST",
            format!("/v1/vms/{id}/runs/delete"),
            Some(json!({"ids":[run]})),
        ),
        _ => (
            "POST",
            format!("/v1/vms/{id}/actions"),
            Some(json!({"action":action})),
        ),
    };
    request_status(method, &path, body, csrf, None).await
}

// Only reads issued after the failed action can confirm its outcome. Never replay the mutation.
async fn reconcile_action(
    mut state: Signal<ActionState>,
    generation: u64,
    id: &str,
    action: &str,
    onchanged: EventHandler<()>,
    auth: Auth,
    session_revision: u64,
) {
    let path = format!("/v1/vms/{}", encode(id));
    while state.read().is_recovering(generation) {
        if auth.session_revision() != session_revision {
            state.write().stop_recovery(generation);
            return;
        }
        let result = request_status("GET", &path, None, "", None).await;
        if auth.session_revision() != session_revision {
            state.write().stop_recovery(generation);
            return;
        }
        if !state.read().is_recovering(generation) {
            return;
        }
        match result {
            Ok(vm) if state.write().reconcile(generation, id, action, &vm) => {
                onchanged.call(());
                return;
            }
            Err(error) if matches!(error.status, 401 | 403 | 404) => {
                state.write().stop_recovery(generation);
                return;
            }
            _ => {}
        }
        if !state.write().retry_recovery(generation) {
            onchanged.call(());
            return;
        }
        gloo_timers::future::TimeoutFuture::new(5000).await;
    }
}
