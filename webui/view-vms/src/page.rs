use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get, request_status};
use firemage_webui_view_vm_detail::VmDetail;

/// Full VM page; `run` scopes a Job's tabs to one run and adds it to the breadcrumb.
#[component]
pub fn VmPage(id: String, tab: firemage_webui_routes::VmTab, run: Option<String>) -> Element {
    let mut refresh = use_signal(|| 0u32);
    let vm = use_resource(use_reactive((&id,), move |(vm_id,)| {
        let _ = refresh();
        let id = encode(&vm_id);
        async move { request_status("GET", &format!("/v1/vms/{id}"), None, "", None).await }
    }));
    let mut current = use_signal(|| None::<serde_json::Value>);
    use_effect(move || {
        if let Some(Ok(value)) = vm.read().as_ref() {
            current.set(Some(value.clone()));
        }
    });
    let run_row = use_resource({
        let id = id.clone();
        let run = run.clone();
        move || {
            let path = run
                .as_ref()
                .map(|run| format!("/v1/vms/{}/runs/{}", encode(&id), encode(run)));
            async move {
                match path {
                    Some(path) => get(&path).await.ok(),
                    None => None,
                }
            }
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !vm.pending() {
                refresh += 1;
            }
        }
    });
    let displayed = current()
        .filter(|vm| vm["id"] == id)
        .filter(|_| !matches!(vm.read().as_ref(), Some(Err(error)) if !error.is_transport()));
    let name = displayed
        .as_ref()
        .map(|vm| firemage_webui_provider_api::text(&vm["spec"], "name"))
        .unwrap_or_else(|| "VM details".into());
    let run_number = run_row
        .read()
        .as_ref()
        .and_then(|row| row.as_ref().map(|row| row["number"].to_string()));
    rsx! {
        div { class: "vm-page-breadcrumb",
            Link { to: "/vms", "Virtual machines" } span { "/" }
            if run.is_some() {
                Link { to: format!("/vms/{id}/overview"), "{name}" } span { "/" }
                span { if let Some(number) = run_number { "Run #{number}" } else { "Run" } }
            } else {
                span { "{name}" }
            }
        }
        if let Some(Err(error)) = vm.read().as_ref() {
            Notice { message: error.to_string() }
        }
        match displayed {
            Some(vm) => rsx! { VmDetail {
                vm: vm.clone(), full_page: true, selected_tab: tab, run: run.clone(),
                onchanged: move |_| refresh += 1,
                onclose: move |_| firemage_webui_routes::navigate(firemage_webui_routes::Page::Vms),
            } },
            None if vm.read().as_ref().is_some_and(Result::is_err) => rsx! {},
            None => rsx! { p { "Loading VM…" } },
        }
    }
}

#[component]
pub fn CreateVmPage() -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    if !auth.is_admin() {
        return rsx! { Notice { message: "Administrator access is required to create a VM." } };
    }
    rsx! { firemage_webui_view_vm_editor::VmEditor {
        onclose: move |_| firemage_webui_routes::navigate(firemage_webui_routes::Page::Vms),
        onsaved: move |id: String| firemage_webui_routes::navigate_vm(&id),
    } }
}

#[component]
pub fn EditVmPage(id: String) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let vm_id = id.clone();
    let mut vm = use_resource(move || {
        let id = encode(&id);
        async move { get(&format!("/v1/vms/{id}")).await }
    });
    let mut current = use_signal(|| None::<serde_json::Value>);
    use_effect(move || {
        if let Some(Ok(value)) = vm.read().as_ref() {
            current.set(Some(value.clone()));
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !vm.pending() {
                vm.restart();
            }
        }
    });
    if !auth.is_admin() {
        return rsx! { Notice { message: "Administrator access is required to edit a VM." } };
    }
    rsx! {
        if let Some(Err(error)) = vm.read().as_ref() { Notice { message: error.clone() } }
        match current() {
            Some(vm) => rsx! { firemage_webui_view_vm_editor::VmEditor {
                key: "{vm_id}", vm,
                onclose: move |_| firemage_webui_routes::navigate_vm(&vm_id),
                onsaved: move |id: String| firemage_webui_routes::navigate_vm(&id),
            } },
            None => rsx! { p { "Loading VM…" } },
        }
    }
}
