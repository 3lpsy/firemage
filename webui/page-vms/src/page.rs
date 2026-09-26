use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get};
use firemage_webui_view_vm_detail::VmDetail;

/// Full VM page; `run` scopes a Job's tabs to one run and adds it to the breadcrumb.
#[component]
pub fn VmPage(id: String, tab: firemage_webui_routes::VmTab, run: Option<String>) -> Element {
    let mut refresh = use_signal(|| 0u32);
    let vm_id = id.clone();
    let vm = use_resource(move || {
        let _ = refresh();
        let id = encode(&vm_id);
        async move { get(&format!("/v1/vms/{id}")).await }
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
            refresh += 1;
        }
    });
    let name = vm
        .read()
        .as_ref()
        .and_then(|vm| vm.as_ref().ok())
        .map(|vm| firemage_webui_provider_api::text(&vm["spec"], "name"))
        .unwrap_or_else(|| "VM details".into());
    let run_number = run_row
        .read()
        .as_ref()
        .and_then(|row| row.as_ref().map(|row| row["number"].to_string()));
    rsx! {
        div { class: "vm-page-breadcrumb",
            a { href: "#vms", "Virtual machines" } span { "/" }
            if run.is_some() {
                a { href: "#vms/{id}/overview", "{name}" } span { "/" }
                span { if let Some(number) = run_number { "Run #{number}" } else { "Run" } }
            } else {
                span { "{name}" }
            }
        }
        match vm.read().as_ref() {
            Some(Ok(vm)) => rsx! { VmDetail {
                vm: vm.clone(), full_page: true, selected_tab: tab, run: run.clone(),
                onchanged: move |_| refresh += 1,
                onclose: move |_| firemage_webui_routes::navigate(firemage_webui_routes::Page::Vms),
            } },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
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
    let vm = use_resource(move || {
        let id = encode(&id);
        async move { get(&format!("/v1/vms/{id}")).await }
    });
    if !auth.is_admin() {
        return rsx! { Notice { message: "Administrator access is required to edit a VM." } };
    }
    rsx! {
        match vm.read().as_ref() {
            Some(Ok(vm)) if matches!(vm["state"].as_str(), Some("defined" | "stopped" | "failed")) => rsx! { firemage_webui_view_vm_editor::VmEditor {
                key: "{vm_id}", vm: vm.clone(),
                onclose: move |_| firemage_webui_routes::navigate_vm(&vm_id),
                onsaved: move |id: String| firemage_webui_routes::navigate_vm(&id),
            } },
            Some(Ok(_)) => rsx! {
                Notice { message: "Stop the VM before editing its configuration." }
                a { href: "#vms/{vm_id}/overview", "Back to virtual machine" }
            },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
            None => rsx! { p { "Loading VM…" } },
        }
    }
}
