//! First-class mount inventory, source policy editing and synchronization status.
mod editor;
mod fields;
mod grants;
mod model;
mod page;
mod row;
mod source;
mod summary;
#[cfg(test)]
mod tests;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Empty, Notice};
use firemage_webui_component_layout::CatalogTable;
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn Mounts() -> Element {
    let path = firemage_webui_routes::use_mount_path();
    let path = path();
    rsx! {
        style { {include_str!("style.css")} {firemage_webui_view_mounts::STYLE} }
        if path == "new" {
            page::CreateMountPage {}
        } else if let Some(id) = path.strip_suffix("/edit").filter(|id| !id.is_empty() && !id.contains('/')) {
            for id in [id] {
                page::EditMountPage { key: "{id}", id: id.to_owned() }
            }
        } else {
            Inventory {}
        }
    }
}

#[component]
fn Inventory() -> Element {
    let auth = use_auth();
    let mut refresh = use_signal(|| 0);
    let mut search = use_signal(String::new);
    let mut expanded = use_signal(|| None::<String>);
    let pagination = firemage_webui_component_controls::use_pagination(search());
    let mut diagnostics = use_signal(
        std::collections::BTreeMap::<String, Vec<firemage_mount_types::MountDiagnostics>>::new,
    );
    let mut diagnostic_errors = use_signal(std::collections::BTreeMap::<String, String>::new);
    let mut deleting = use_signal(|| None::<Value>);
    let mut error = use_signal(String::new);
    let rows = use_resource(move || {
        let _ = refresh();
        async { get("/v1/mounts").await }
    });
    let mut health = use_signal(std::collections::BTreeMap::<String, Result<firemage_mount_types::VmMountStatus, String>>::new);
    let mut retained_health =
        use_signal(std::collections::BTreeMap::<String, firemage_mount_types::VmMountStatus>::new);
    use_future(move || async move {
        loop {
            let query = search().to_lowercase();
            let ids = rows
                .read()
                .as_ref()
                .and_then(|value| value.as_ref().ok())
                .map(|value| {
                    let filtered: Vec<_> = value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|row| matches_search(row, &query))
                        .collect();
                    pagination
                        .slice(&filtered)
                        .iter()
                        .flat_map(|row| {
                            row["attachments"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|attachment| {
                                    attachment["vm_id"].as_str().map(str::to_owned)
                                })
                        })
                        .collect::<std::collections::BTreeSet<_>>()
                })
                .unwrap_or_default();
            let mut next = std::collections::BTreeMap::new();
            for id in ids {
                let value = match get(&format!("/v1/vms/{}/mounts/status", encode(&id))).await {
                    Ok(value) => {
                        serde_json::from_value::<firemage_mount_types::VmMountStatus>(value)
                            .map_err(|error| error.to_string())
                    }
                    Err(error) => Err(error),
                };
                if let Ok(view) = &value {
                    retained_health.write().insert(id.clone(), view.clone());
                }
                next.insert(id, value);
            }
            health.set(next);
            let ids: Vec<_> = health.read().keys().cloned().collect();
            for id in ids {
                let result = get(&format!("/v1/vms/{}/mounts/diagnostics", encode(&id)))
                    .await
                    .and_then(|value| {
                        serde_json::from_value(value)
                            .map_err(|error| format!("Invalid mount diagnostics: {error}"))
                    });
                match result {
                    Ok(values) => {
                        diagnostics.write().insert(id.clone(), values);
                        diagnostic_errors.write().remove(&id);
                    }
                    Err(error) => {
                        diagnostic_errors.write().insert(id, error);
                    }
                }
            }
            gloo_timers::future::TimeoutFuture::new(3000).await;
        }
    });
    rsx! {
        div {class:"heading",h1 {"Mounts"}div {class:"actions",
            button {onclick:move |_|refresh+=1,"Refresh"}
            if auth.is_admin(){button {class:"primary",onclick:move |_|firemage_webui_routes::navigate_mount_editor(None),"Create mount"}}
        }}
        Notice {message:error()}
        input {class:"mount-search",r#type:"search",placeholder:"Search mounts","aria-label":"Search mounts",value:search(),oninput:move |e|search.set(e.value())}
        match rows.read().as_ref(){
            None=>rsx! {p {class:"muted","Loading mounts…"}},
            Some(Err(message))=>rsx! {Notice {message:message.clone()}},
            Some(Ok(value))=> {
                let filtered: Vec<_> = value.as_array().into_iter().flatten().filter(|row|matches_search(row, &search().to_lowercase())).collect();
                rsx! {
                if value.as_array().is_none_or(Vec::is_empty){Empty {title:"No mounts",description:"Create a mount to synchronize directories or object storage with your VMs."}}
                else {CatalogTable {headers: &["Name", "Source", "Conflict winner", "VMs", "Status"],
                    for row in pagination.slice(&filtered).iter().copied(){
                        {let id=text(row,"id");let open=expanded().as_deref()==Some(id.as_str());rsx! {
                            row::MountRow {diagnostics: diagnostics(), diagnostic_errors: diagnostic_errors(), key:"{id}",row:row.clone(),health:health(),retained_health:retained_health(),expanded:open,ontoggle:move |_|expanded.set(if open{None}else{Some(id.clone())}),onedit:move|row|firemage_webui_routes::navigate_mount_editor(Some(&text(&row,"id"))),ondelete:move|row|deleting.set(Some(row)),onchanged:move |_|refresh+=1}
                        }}
                    }
                }}
                firemage_webui_component_controls::Pager { pagination, total: filtered.len(), resource_total: value.as_array().map_or(0, Vec::len), label: "Mount pages" }
            }},
        }
        if let Some(row)=deleting(){Confirm {title:"Delete mount?",description:format!("Remove {}? Detach it from all VMs first. Source files are preserved.",text(&row,"name")),label:"Delete mount",onclose:move |_|deleting.set(None),onconfirm:move |_|{let path=format!("/v1/mounts/{}",encode(&text(&row,"id")));deleting.set(None);spawn(async move{match request("DELETE",&path,None,&auth.csrf()).await{Ok(_)=>refresh+=1,Err(e)=>error.set(e)}});}}}
    }
}

fn matches_search(row: &Value, query: &str) -> bool {
    format!(
        "{} {}",
        text(row, "name"),
        model::source_label(&row["source"])
    )
    .to_lowercase()
    .contains(query)
}
