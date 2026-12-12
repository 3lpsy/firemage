use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Empty, Notice, RowDisclosure, size};
use firemage_webui_provider_api::{encode, get, request, timestamp};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{ServiceEvent, ServiceEventPage};
use serde_json::json;

#[component]
pub fn ServiceTraffic(
    #[props(default)] map_id: String,
    enabled: bool,
    #[props(default)] vm_id: Option<String>,
    #[props(default)] run: Option<String>,
) -> Element {
    let auth = use_auth();
    let mut protocol = use_signal(String::new);
    let mut state = use_signal(String::new);
    let mut route = use_signal(String::new);
    let mut refresh = use_signal(|| 0u64);
    let pagination = firemage_webui_component_controls::use_cursor_pagination(format!(
        "{map_id}/{vm_id:?}/{run:?}/{}/{}/{}",
        route(),
        protocol(),
        state()
    ));
    let mut expanded = use_signal(|| None::<i64>);
    let mut error = use_signal(String::new);
    let mut clearing = use_signal(|| false);
    let mut cached = use_signal(Vec::<ServiceEvent>::new);
    let mut resource_total = use_signal(|| 0u64);
    let mut next = use_signal(|| None::<i64>);
    let aggregate = map_id.is_empty();
    let base = if aggregate {
        format!(
            "/v1/vms/{}/services/events",
            encode(vm_id.as_deref().unwrap_or_default())
        )
    } else {
        format!("/v1/service-maps/{}/events", encode(&map_id))
    };
    let map = use_resource({
        let id = map_id.clone();
        move || {
            let path = format!("/v1/service-maps/{}", encode(&id));
            async move {
                if aggregate {
                    Ok(serde_json::Value::Null)
                } else {
                    get(&path).await
                }
            }
        }
    });
    let query = event_query(
        vm_id.as_deref(),
        run.as_deref(),
        &route(),
        &protocol(),
        &state(),
    );
    let rows = use_resource({
        let base = base.clone();
        let vm = vm_id.clone();
        let run = run.clone();
        move || {
            let _ = refresh();
            let cursor = pagination.before();
            let limit = pagination.size();
            let query = event_query(
                vm.as_deref(),
                run.as_deref(),
                &route(),
                &protocol(),
                &state(),
            );
            let path = base.clone();
            async move {
                let before = cursor
                    .map(|value| format!("&before={value}"))
                    .unwrap_or_default();
                let query = query.replace("limit=100", &format!("limit={limit}"));
                let page: ServiceEventPage =
                    serde_json::from_value(get(&format!("{path}?{query}{before}")).await?)
                        .map_err(|error| error.to_string())?;
                Ok::<_, String>((page.events, page.next_cursor, page.resource_total))
            }
        }
    });
    use_effect(move || match rows.read().as_ref() {
        Some(Ok((events, cursor, total))) => {
            cached.set(events.clone());
            next.set(*cursor);
            resource_total.set(*total);
            error.set(String::new());
        }
        Some(Err(message)) => error.set(message.clone()),
        None => {}
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(3000).await;
            if !rows.pending() {
                refresh += 1;
            }
        }
    });
    let export = format!("{base}/export?{query}");
    let clear = format!("/v1/service-maps/{}/events", encode(&map_id));
    rsx! {style{{crate::STYLE}}section{class:"service-traffic",
        div{class:"heading compact",h2{"Inbound traffic"}div{class:"actions",a{class:"button",href:export,download:"service-events.jsonl","Export JSONL"}button{onclick:move|_|refresh+=1,"Refresh"}if auth.is_admin()&&!aggregate{button{class:"danger subtle",onclick:move|_|clearing.set(true),"Clear history"}}}}
        if !enabled&&!aggregate{p{class:"small muted","Monitoring is off. Existing history remains available; new connections are not recorded."}}
        Notice{message:error()}
        div{class:"service-traffic-filter",
            if !aggregate {div{class:"field",label{r#for:"service-traffic-route","Route"}
                firemage_webui_component_controls::ResourceSelect { id:"service-traffic-route",value:route(),placeholder:"All routes",disabled:!map.read().as_ref().is_some_and(Result::is_ok),
                    options:map.read().as_ref().and_then(|result|result.as_ref().ok()).and_then(|value|value["definition"]["routes"].as_array()).into_iter().flatten().map(|row|(row["id"].as_str().unwrap_or_default().to_owned(),row["name"].as_str().unwrap_or_default().to_owned())).collect(),
                    onchange:move|value|{route.set(value);pagination.reset();cached.set(vec![]);expanded.set(None);},
                }
                if map.read().is_none(){span{role:"status","Loading routes…"}}
                if let Some(Err(message))=map.read().as_ref(){Notice{message:message.clone()}}
            }}
            label{class:"field",r#for:"service-traffic-protocol",span{"Protocol"}select{id:"service-traffic-protocol",value:protocol(),onchange:move|event|{protocol.set(event.value());pagination.reset();cached.set(vec![]);expanded.set(None);},option{value:"","All protocols"}for(value,label)in[("tcp","TCP"),("udp","UDP"),("tls","TLS"),("http","HTTP"),("websocket","WebSocket")]{option{value,selected:protocol()==value,"{label}"}}}}
            label{class:"field",r#for:"service-traffic-state",span{"State"}select{id:"service-traffic-state",value:state(),onchange:move|event|{state.set(event.value());pagination.reset();cached.set(vec![]);expanded.set(None);},option{value:"","All states"}for(value,label)in[("open","Open"),("closed","Closed"),("interrupted","Interrupted")]{option{value,selected:state()==value,"{label}"}}}}
        }
        if cached.read().is_empty(){if rows.read().is_none(){p{role:"status","Loading connections…"}}else{Empty{title:"No connections",description:"No recorded traffic matches these filters."}}}
        else{div{class:"service-table-scroll",table{thead{tr{th{"Started"}th{"Protocol"}th{"Destination"}th{"To guest"}th{"From guest"}th{"State"}th{"aria-label":"Details"}}}tbody{
            for event in cached(){tr{key:"event-{event.id}",td{"{timestamp(&json!(event.started_at_ms/1000))}"}td{"{event.protocol}"}td{class:"mono small",r#"{event.hostname.as_deref().unwrap_or("Guest port")}"#}td{"{size(event.bytes_in)}"}td{"{size(event.bytes_out)}"}td{"{event.state}"}td{class:"vm-row-chevron",RowDisclosure{class:"service-catalog-toggle",open:expanded()==Some(event.id),label:"Toggle connection details",onclick:move |_|expanded.set(if expanded()==Some(event.id){None}else{Some(event.id)})}}}
                if expanded()==Some(event.id){tr{class:"service-event-detail mount-detail-row",td{colspan:7,dl{class:"key-values",
                    dt{"Duration"}dd{"{event.updated_at_ms.saturating_sub(event.started_at_ms)/1000} s"}
                    if let Some(vm)=event.vm_id.as_deref(){dt{"VM"}dd{Link{to:format!("/vms/{vm}/services"),"View VM"}}}
                    if let Some(run)=event.run_id.as_deref(){dt{"Run"}dd{class:"mono small","{run}"}}
                    if let Some(client)=event.client_address.as_deref(){dt{"Client"}dd{class:"mono","{client}"}}
                    if let Some(method)=event.method.as_deref(){dt{"Request"}dd{r#"{method} {event.path.as_deref().unwrap_or("/")}"#}}
                    if let Some(status)=event.status{dt{"Response"}dd{"{status}"}}
                    if let Some(reason)=event.termination.as_deref(){dt{"Ended"}dd{{termination_label(reason)}}}
                }}}}
            }
        }}}}
        firemage_webui_component_controls::CursorPager { pagination, count: cached.read().len(), next: next(), resource_total: Some(resource_total()), busy: rows.pending() }
        if clearing(){Confirm{title:"Clear service history?",description:"Delete all stored connection metadata for this service map, including records outside these filters.",label:"Clear history",onclose:move|_|clearing.set(false),onconfirm:move|_|{let path=clear.clone();clearing.set(false);spawn(async move{match request("DELETE",&path,None,&auth.csrf()).await{Ok(_)=>{cached.set(vec![]);pagination.reset();refresh+=1;},Err(message)=>error.set(message)}});}}}
    }}
}
pub(crate) fn event_query(
    vm: Option<&str>,
    run: Option<&str>,
    route: &str,
    protocol: &str,
    state: &str,
) -> String {
    let mut result = vec!["limit=100".to_owned()];
    for (key, value) in [
        ("vm", vm),
        ("run", run),
        ("route", Some(route)),
        ("protocol", Some(protocol)),
        ("state", Some(state)),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            result.push(format!("{key}={}", encode(value)));
        }
    }
    result.join("&")
}

fn termination_label(value: &str) -> &str {
    match value {
        "peer-eof" => "Peer disconnected",
        "io-error" => "Connection error",
        "idle-timeout" => "Idle timeout",
        "cancelled" => "Stopped",
        "process-exit" => "Process exited",
        "denied" => "Limit reached",
        "unavailable" => "Target unavailable",
        _ => value,
    }
}
