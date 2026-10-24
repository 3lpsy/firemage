//! Service map inventory and route configuration.
mod page;
mod traffic;
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Confirm, Empty, Notice, Pager, RowDisclosure, use_pagination,
};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::navigate_service_editor;
use firemage_webui_view_services::{ServiceSummary, listener_label, state_label};
use serde_json::Value;

#[component]
pub fn Services() -> Element {
    let auth = use_auth();
    let route = firemage_webui_routes::use_service_path();
    let mut refresh = use_signal(|| 0u64);
    let mut search = use_signal(String::new);
    let mut protocol = use_signal(String::new);
    let pagination = use_pagination(format!("{}|{}", search(), protocol()));
    let mut expanded = use_signal(String::new);
    let mut deleting = use_signal(|| None::<Value>);
    let mut error = use_signal(String::new);
    let mut cached = use_signal(Vec::<Value>::new);
    let rows = use_resource(move || {
        let _ = refresh();
        async { get("/v1/service-maps").await }
    });
    use_effect(move || {
        if let Some(Ok(value)) = rows.read().as_ref()
            && let Some(rows) = value.as_array()
        {
            cached.set(rows.clone());
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !rows.pending() {
                refresh += 1;
            }
        }
    });
    // Editor routes render in place so returning keeps the expanded row and cached rows.
    let path = route();
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["new"] => return rsx! { page::CreateServicePage { onsaved: move |_| refresh += 1 } },
        [id, "edit"] if !id.is_empty() => {
            return rsx! { for id in [id] { page::EditServicePage { key: "{id}", id: id.to_string(), onsaved: move |_| refresh += 1 } } };
        }
        [id, "traffic"] if !id.is_empty() => {
            return rsx! { traffic::TrafficPage { key: "{id}", id: id.to_string() } };
        }
        _ => {}
    }

    let filtered: Vec<_> = cached()
        .into_iter()
        .filter(|row| {
            text(&row["definition"], "alias")
                .to_lowercase()
                .contains(&search().to_lowercase())
                && (protocol().is_empty()
                    || listener_label(&row["definition"]["listener"]) == protocol())
        })
        .collect();
    rsx! {style{{firemage_webui_view_services::STYLE}}
        div{class:"heading",h1{"Services"}div{class:"actions",button{onclick:move|_|refresh+=1,"Refresh"}if auth.is_admin(){button{class:"primary",onclick:move|_|navigate_service_editor(None),"Create service map"}}}}
        Notice{message:error()}
        if let Some(Err(message))=rows.read().as_ref(){Notice{message:message.clone()}}
        div{class:"service-toolbar",input{r#type:"search","aria-label":"Search services",placeholder:"Search services",value:search(),oninput:move|event|search.set(event.value())}
            select{"aria-label":"Filter service protocol",value:protocol(),onchange:move|event|protocol.set(event.value()),option{value:"","All protocols"}for value in ["TCP","UDP","HTTP","HTTPS","TLS stream","TLS passthrough"]{option{value,selected:protocol()==value,"{value}"}}}
        }
        if rows.read().is_none()&&cached.read().is_empty(){p{role:"status","Loading services…"}}
        else if cached.read().is_empty(){Empty{title:"No service maps",description:"Publish a guest port or route hostnames to your VMs. Services are opt in."}}
        else{div{class:"service-table-scroll",table{thead{tr{th{"Name"}th{"Listener"}th{"Protocol"}th{"Routes"}th{"State"}th{"aria-label":"Details"}}}tbody{
            for row in pagination.slice(&filtered).iter().cloned(){
                {let id=text(&row,"id");let open=expanded()==id;let toggle_id=id.clone();rsx!{
                    tr{key:"{id}",td{strong{r#"{text(&row["definition"],"alias")}"#}}
                        td{class:"mono",r#"{firemage_webui_provider_api::authority_host(&text(&row["definition"]["listener"]["bind"],"address"))}:{row["definition"]["listener"]["bind"]["port"]}"#}
                        td{r#"{listener_label(&row["definition"]["listener"])}"#}td{r#"{row["definition"]["routes"].as_array().map_or(0,Vec::len)}"#}td{class:"service-state",r#"{state_label(&text(&row["status"],"state"))}"#}td{class:"vm-row-chevron",RowDisclosure{class:"service-catalog-toggle",open,label:format!("Toggle {} details",text(&row["definition"],"alias")),onclick:move |_|expanded.set(if open{String::new()}else{toggle_id.clone()})}}
                    }
                    if open{tr{class:"service-expanded mount-detail-row",td{colspan:6,div{class:"service-detail",
                        div{class:"service-detail-header",h2{r#"{text(&row["definition"],"alias")}"#}div{class:"actions",
                            a { class: "button", href: format!("#services/{}/traffic", encode(&id)), "View traffic" }
                            if auth.is_admin(){button{onclick:{let id=id.clone();move|_|navigate_service_editor(Some(&id))},"Edit"}button{class:"danger subtle",onclick:{let row=row.clone();move|_|deleting.set(Some(row.clone()))},"Delete"}}
                        }}
                        ServiceSummary{row:row.clone()}
                    }}}}
                }}
            }
        }}}}
        Pager { pagination, total: filtered.len(), resource_total: cached.read().len(), label: "Service pages" }
        if let Some(row)=deleting(){Confirm{title:"Delete service map?",description:format!("Remove {}? Detach its routes from VMs first.",text(&row["definition"],"alias")),label:"Delete service map",onclose:move|_|deleting.set(None),onconfirm:move|_|{let path=format!("/v1/service-maps/{}?revision={}",encode(&text(&row,"id")),row["revision"].as_u64().unwrap_or_default());deleting.set(None);spawn(async move{match request("DELETE",&path,None,&auth.csrf()).await{Ok(_)=>refresh+=1,Err(message)=>error.set(message)}});}}}
    }
}
