use dioxus::prelude::*;
use firemage_svcmap::ServiceAttachment;
use firemage_webui_component_controls::{Icon, Modal, Notice};
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

pub fn from_spec(spec: &Value) -> Vec<ServiceAttachment> {
    serde_json::from_value(spec["services"].clone()).unwrap_or_default()
}
pub fn apply(spec: &mut Value, services: &[ServiceAttachment]) -> Result<(), String> {
    firemage_wire::validate_service_attachments(services).map_err(|error| error.to_string())?;
    spec["services"] = serde_json::to_value(services).map_err(|error| error.to_string())?;
    Ok(())
}
#[component]
pub fn ServiceFields(
    mut value: Signal<Vec<ServiceAttachment>>,
    #[props(default)] vm_id: String,
) -> Element {
    let mut catalog = use_resource(|| async { get("/v1/service-maps").await });
    let mut creating = use_signal(|| false);
    let rows = catalog
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rsx! {style{{crate::STYLE}}
        section{class:"service-attachments",
            div{class:"heading compact",h3{"Published services"}div{class:"actions",button{r#type:"button",class:"icon-button","aria-label":"Refresh services",onclick:move|_|catalog.restart(),Icon{name:"refresh",size:16}}button{r#type:"button",disabled:value.read().len()>=32,onclick:move|_|creating.set(true),"Create service map"}}}
            p{class:"small muted","Publishing is opt in. Routes connect only to the current active run and never start a job."}
            if let Some(Err(message))=catalog.read().as_ref(){Notice{message:message.clone()}}
            for index in 0..value.read().len(){
                {let selected=rows.iter().find(|row|row["id"]==value.read()[index].service_map_id);let routes=selected.and_then(|row|row["definition"]["routes"].as_array()).cloned().unwrap_or_default();let current_vm=vm_id.clone();rsx!{
                    div{class:"service-attachment-row",
                        div{class:"field",label{r#for:"service-map-choice-{index}","Service map"}
                            firemage_webui_component_controls::ResourceSelect { id:"service-map-choice-{index}",value:value.read()[index].service_map_id.clone(),placeholder:"Choose a service map",
                                options:rows.iter().map(|row|(text(row,"id"),text(&row["definition"],"alias"))).collect(),
                                onchange:move|id|{let mut values=value.write();values[index].service_map_id=id;values[index].route_id.clear();},
                            }
                        }
                        div{class:"field",
                            div{class:"destination-field-label",label{r#for:"service-route-choice-{index}","Route"}button{r#type:"button",class:"icon-button danger subtle","aria-label":"Detach service {index+1}",onclick:move|_|{value.write().remove(index);},Icon{name:"close"}}}
                            firemage_webui_component_controls::ResourceSelect { id:"service-route-choice-{index}",value:value.read()[index].route_id.clone(),placeholder:"Choose a route",
                                options:routes.iter().map(|route|(text(route,"id"),format!("{} · {}",text(route,"name"),route["guest_port"]))).collect(),
                                disabled_options:routes.iter().filter(|route|selected.and_then(|row|row["attachments"].as_array()).into_iter().flatten().any(|binding|binding["route_id"]==route["id"]&&binding["vm_id"]!=current_vm)).map(|route|text(route,"id")).collect(),
                                onchange:move|id|value.write()[index].route_id=id,
                            }
                        }
                    }
                }}
            }
            if value.read().is_empty(){p{class:"small muted","No services attached."}}
            button{r#type:"button",disabled:value.read().len()>=32,onclick:move|_|value.write().push(ServiceAttachment{service_map_id:String::new(),route_id:String::new()}),"+ Attach service"}
        }
        if creating(){Modal{title:"Create service map",onclose:move|_|creating.set(false),crate::ServiceEditor{initial:Value::Null,draft_vm:true,onclose:move|_|creating.set(false),onsaved:move|row:Value|{
            let route=row["definition"]["routes"].as_array().and_then(|routes|routes.first());
            if let Some(route)=route{value.write().push(ServiceAttachment{service_map_id:text(&row,"id"),route_id:text(route,"id")});}
            catalog.restart();creating.set(false);
        }}}}
    }
}
