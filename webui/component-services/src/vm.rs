use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Empty, Notice, SectionHeading, VmUpdateHint, is_vm_update_allowed,
};
use firemage_webui_provider_api::{get, text, use_vm_updates};
use serde_json::Value;

#[component]
pub fn VmServices(
    vm: Value,
    #[props(default)] run: Option<String>,
    onchanged: EventHandler<()>,
    #[props(default)] tools: Option<Element>,
) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let mut editing = use_signal(|| false);
    let mut updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit = is_vm_update_allowed(&vm, &status, "services");
    let id = text(&vm, "id");
    let mut refresh = use_signal(|| 0u64);
    let maps = use_resource(move || {
        let _ = refresh();
        async { get("/v1/service-maps").await }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !maps.pending() {
                refresh += 1;
            }
        }
    });
    let mut cached = use_signal(Vec::<Value>::new);
    use_effect(move || {
        if let Some(Ok(value)) = maps.read().as_ref()
            && let Some(rows) = value.as_array()
        {
            cached.set(rows.clone());
        }
    });
    let rows = cached();
    let attached: Vec<_> = rows
        .into_iter()
        .filter(|row| {
            row["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|binding| binding["vm_id"] == id)
        })
        .map(|mut row| {
            let routes: Vec<_> = row["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|binding| binding["vm_id"] == id)
                .map(|binding| binding["route_id"].clone())
                .collect();
            if let Some(values) = row["definition"]["routes"].as_array_mut() {
                values.retain(|route| routes.contains(&route["id"]));
            }
            row
        })
        .collect();
    let traffic_key = format!("{}:{}", id, run.as_deref().unwrap_or_default());
    rsx! {style{{crate::STYLE}}
        SectionHeading { title: "Services", {tools}
            if auth.is_admin() { button { disabled: !can_edit, onclick: move |_| editing.set(true), "Edit attachments" } }
        }
        VmUpdateHint { vm: vm.clone(), status, field: "services" }
        p{class:"small muted","Service routes follow the current active run. A stopped job remains configured and receives no traffic."}
        if let Some(Err(message))=maps.read().as_ref(){Notice{message:message.clone()}}
        if attached.is_empty(){Empty{title:"No service routes",description:"Attach a service map when editing this VM to publish a guest port."}}
        for row in &attached{details{class:"service-vm-map",open:true,summary{strong{r#"{text(&row["definition"],"alias")}"#}span{class:"muted",r#" · {crate::state_label(&text(&row["status"],"state"))}"#}}crate::ServiceSummary{row:row.clone()}
        }}
        {rsx! {crate::ServiceTraffic{key:"{traffic_key}",enabled:true,vm_id:Some(id),run}}}
        if editing() { crate::vm_editor::VmServiceEditor { vm: vm.clone(), onclose: move |_| editing.set(false), onsaved: move |_| { editing.set(false); refresh += 1; updates.restart(); onchanged.call(()); } } }
    }
}
