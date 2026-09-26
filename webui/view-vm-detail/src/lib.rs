//! Selected VM lifecycle controls and operational views.
mod actions_help;
mod advanced;
mod attachments;
mod content;
mod dialogs;
mod duplicate;
mod header;
mod lifecycle;
mod tabs;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{VmTab, navigate_vm_tab, vm_tab_path};
use serde_json::{Value, json};

/// `run` scopes a Job's Serial, Network, Files and Firecracker logs to one run; `None` follows the latest.
#[component]
pub fn VmDetail(
    vm: Value,
    onchanged: EventHandler<()>,
    onclose: EventHandler<()>,
    #[props(default)] full_page: bool,
    #[props(default)] selected_tab: VmTab,
    #[props(default)] run: Option<String>,
) -> Element {
    let auth = use_auth();
    let networks =
        use_resource(|| async { firemage_webui_provider_api::get("/v1/networks").await });
    let network_id = text(&vm["spec"]["network"], "network");
    let network_name = networks
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|value| value.as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["id"] == network_id)
                .or_else(|| rows.iter().find(|row| row["name"] == network_id))
        })
        .map(|row| text(row, "name"))
        .unwrap_or_else(|| {
            if network_id.is_empty() {
                "No network".into()
            } else {
                "Network unavailable".into()
            }
        });
    let id = text(&vm, "id");
    let is_job = vm["spec"]["kind"] == "job";
    let mut tab = use_signal(VmTab::default);
    let requested_tab = if full_page { selected_tab } else { tab() };
    // A tab the type does not offer (Snapshots on a Job, History on a Persistent VM) opens Overview.
    let active_tab = if requested_tab.is_shown_for(is_job) {
        requested_tab
    } else {
        if full_page {
            firemage_webui_routes::ensure_canonical_vm_tab(&id, VmTab::default(), run.as_deref());
        }
        VmTab::default()
    };
    let mut duplicating = use_signal(|| false);
    let mut overriding = use_signal(|| false);
    let edit_id = id.clone();
    let edit =
        EventHandler::new(move |_: ()| firemage_webui_routes::navigate_vm_editor(Some(&edit_id)));
    let mut confirm = use_signal(String::new);
    let delete_snapshots = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    // Job runs: the latest one drives the header, the scoped one binds run-aware tabs.
    let mut runs_refresh = use_signal(|| 0u32);
    let runs = use_resource({
        let id = id.clone();
        move || {
            let _ = runs_refresh();
            let path = format!("/v1/vms/{}/runs", encode(&id));
            async move {
                if is_job {
                    get(&path).await
                } else {
                    Ok(json!({"runs":[]}))
                }
            }
        }
    });
    use_future(move || async move {
        if !is_job {
            return;
        }
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            runs_refresh += 1;
        }
    });
    let runs_loaded = runs.read().is_some();
    let run_rows: Vec<Value> = runs
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|v| v["runs"].as_array())
        .cloned()
        .unwrap_or_default();
    let latest = run_rows.first().cloned();
    let scoped = run
        .as_ref()
        .and_then(|run| run_rows.iter().find(|row| row["id"] == *run).cloned());
    // An older run named in the route makes this a run page: its own actions replace the
    // lifecycle bar. The latest run is the live VM and keeps the full header.
    let run_page =
        scoped.is_some() && scoped.as_ref().map(|r| &r["id"]) != latest.as_ref().map(|r| &r["id"]);
    let run_missing =
        run.is_some() && runs.read().as_ref().is_some_and(|r| r.is_ok()) && scoped.is_none();
    let action_id = id.clone();
    let action_run = run.clone();
    let mut action = move |name: String| {
        let id = action_id.clone();
        let run = action_run.clone();
        busy.set(true);
        error.set(String::new());
        spawn(async move {
            let result = match name.as_str() {
                "delete" => {
                    request(
                        "DELETE",
                        &format!("/v1/vms/{id}?delete_snapshots={}", delete_snapshots()),
                        None,
                        &auth.csrf(),
                    )
                    .await
                }
                "delete-run" => {
                    request(
                        "POST",
                        &format!("/v1/vms/{}/runs/delete", encode(&id)),
                        Some(json!({"ids":[run]})),
                        &auth.csrf(),
                    )
                    .await
                }
                _ => {
                    request(
                        "POST",
                        &format!("/v1/vms/{id}/actions"),
                        Some(json!({ "action" : name })),
                        &auth.csrf(),
                    )
                    .await
                }
            };
            match result {
                Ok(_) => {
                    onchanged.call(());
                    runs_refresh += 1;
                    if name == "delete" {
                        onclose.call(());
                    }
                    if name == "delete-run" {
                        navigate_vm_tab(&id, active_tab, None);
                    }
                }
                Err(e) => {
                    error.set(e);
                    onchanged.call(());
                }
            }
            busy.set(false);
        });
    };
    let run_actions = if auth.is_admin() && run_page {
        let deletable = matches!(
            scoped.as_ref().and_then(|r| r["state"].as_str()),
            Some("stopped" | "failed")
        );
        rsx! {
            a { class: "button", href: format!("#{}", vm_tab_path(&id, active_tab, None)), "Back to latest run" }
            button { class: "danger subtle", disabled: busy() || !deletable, onclick: move |_| confirm.set("delete-run".into()), "Delete run" }
        }
    } else {
        rsx! {}
    };
    rsx! {
        aside { id: "vm-detail", class: if full_page { "vm-detail vm-full-page" } else { "vm-detail" },
            header::Header { vm: vm.clone(), full_page, active_tab, run: scoped.clone(), latest: latest.clone(), network_name: network_name.clone(), actions: run_actions, onclose }
            Notice { message: error() }
            if run_missing { Notice { message: "This run no longer exists. Showing the latest run." } }
            if let Some(persisted) = vm["error"].as_str() {
                if !error().starts_with(persisted) { Notice { message: persisted.to_owned() } }
            }
            if auth.is_admin() && !run_page {
                lifecycle::LifecycleBar { vm: vm.clone(), networks: networks.read().as_ref().and_then(|value| value.as_ref().ok()).cloned().unwrap_or_default(),
                    busy, confirm, delete_snapshots, duplicating, overriding,
                    onaction: { let mut action = action.clone(); move |name: String| action(name) }, onedit: edit }
            }
            content::TabRows { active: active_tab, is_job, onselect: {
                let id = id.clone(); let run = run.clone();
                move |selected| if full_page { navigate_vm_tab(&id, selected, run.as_deref()); } else { tab.set(selected); }
            } }
            content::TabContent { vm: vm.clone(), tab: active_tab, network_name: network_name.clone(), is_job, run: scoped.clone().or(latest.clone()), runs_loaded, onchanged, onedit: edit }
            if duplicating() {
                duplicate::DuplicateVm { vm: vm.clone(), onclose: move |_| duplicating.set(false), onsaved: move |new_id: String| {
                    duplicating.set(false); onchanged.call(());
                    firemage_webui_routes::navigate_vm(&new_id);
                } }
            }
            if overriding() {
                firemage_webui_view_run_start::StartWithOverrides { vm: vm.clone(), onclose: move |_| overriding.set(false),
                    onstarted: move |_| { overriding.set(false); onchanged.call(()); runs_refresh += 1; } }
            }
            dialogs::Confirmations { confirm, delete_snapshots, onaction: move |name: String| action(name) }
        }
    }
}
