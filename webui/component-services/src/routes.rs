use crate::{
    controls::{Input, SecretChoice},
    form::{RouteForm, ServiceForm},
    names::StoredNames,
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Icon};
use serde_json::Value;

#[component]
pub fn RouteFields(
    mut form: Signal<ServiceForm>,
    names: StoredNames,
    vms: Vec<Value>,
    secrets: Vec<Value>,
    onrefresh: EventHandler<()>,
    #[props(default)] draft_vm: bool,
) -> Element {
    rsx! {
        div{class:"heading compact",p{class:"small muted","Each route connects to one VM and guest port."}button{r#type:"button",disabled:!form().is_hostname_routed()||form().routes.len()>=64,onclick:move|_|form.write().routes.push(RouteForm::default()),"+ Add route"}}
        for index in 0..form.read().routes.len(){div{class:"service-route",key:"{form.read().routes[index].id}",
            div{class:"service-row-heading",h3{if form().routes[index].name.is_empty(){"Route {index+1}"}else{"{form().routes[index].name}"}}button{r#type:"button",class:"icon-button danger subtle",disabled:form().routes.len()==1,"aria-label":"Remove route {index+1}",onclick:move|_|{form.write().routes.remove(index);},Icon{name:"close"}}}
            div{class:"service-route-columns",
                div{class:"service-destination",h4{"Destination"}
                    Input{id:format!("service-route-name-{index}"),label:"Route name",value:form().routes[index].name.clone(),onchange:move|value|form.write().routes[index].name=value}
                    AliasHint{kind:"service route name",value:form().routes[index].name.clone(),previous:names.route(&form().routes[index].name)}
                    if form().is_hostname_routed(){Input{id:format!("service-route-hosts-{index}"),label:"Hostnames (comma separated)",value:form().routes[index].hostnames.clone(),placeholder:"app.example.com",onchange:move|value|form.write().routes[index].hostnames=value}}
                    div{class:"service-two-columns",
                        if !draft_vm {div{class:"field",label{r#for:"service-route-vm-{index}","Virtual machine"}
                            firemage_webui_component_controls::ResourceSelect { id:"service-route-vm-{index}", value:form().routes[index].vm_id.clone(), placeholder:"Attach later",
                                options:vms.iter().map(|vm|(vm["id"].as_str().unwrap_or_default().to_owned(),vm["spec"]["name"].as_str().unwrap_or("Virtual machine").to_owned())).collect(),
                                onchange:move|id|form.write().routes[index].vm_id=id,
                            }
                        }}
                        Input{id:format!("service-route-port-{index}"),label:"Guest port",value:form().routes[index].guest_port.clone(),number:true,onchange:move|value|form.write().routes[index].guest_port=value}
                    }
                    p{class:"small muted",if draft_vm{"Choose this route after creating the service map. It attaches when you save the VM."}else{"Connects only while the VM is running. Jobs are never started automatically."}}
                }
                div{class:"service-connection",h4{"Guest connection"}
                    details{class:"service-route-family",open:form().routes[index].guest_family!="auto",
                        summary{"Address family"}
                        label{class:"field",r#for:"service-route-family-{index}",span{"Guest address family"}
                            select{id:"service-route-family-{index}",value:form().routes[index].guest_family.clone(),onchange:move|event|form.write().routes[index].guest_family=event.value(),
                                for(value,label)in[("auto","Automatic"),("ipv4","IPv4"),("ipv6","IPv6")]{option{value,selected:form().routes[index].guest_family==value,"{label}"}}
                            }
                        }
                        p{class:"small muted","Automatic uses IPv4 when the VM has it, otherwise IPv6. Choose a family for a service that listens on only one address."}
                    }
                    if form().is_backend_tls_available() {label{class:"field",r#for:"service-route-transport-{index}",span{"Transport"}select{id:"service-route-transport-{index}",value:form().routes[index].transport.clone(),onchange:move|event|form.write().routes[index].transport=event.value(),
                        for(value,label)in[("plain","Plaintext"),("system","TLS · verify with public roots"),("ca","TLS · verify with private CA"),("certificate-pin","TLS · pin certificate"),("public-key-pin","TLS · pin public key"),("insecure","TLS · skip identity verification")]{option{value,selected:form().routes[index].transport==value,"{label}"}}
                    }}
                        if form().routes[index].transport!="plain" {
                            Input{id:format!("service-route-server-name-{index}"),label:"Expected TLS hostname",value:form().routes[index].server_name.clone(),onchange:move|value|form.write().routes[index].server_name=value}
                            if form().routes[index].transport=="ca"{SecretChoice{id:format!("service-route-ca-{index}"),label:"CA secret",value:form().routes[index].ca.clone(),secrets:secrets.clone(),onrefresh,onchange:move|value|form.write().routes[index].ca=value}}
                            if matches!(form().routes[index].transport.as_str(),"certificate-pin"|"public-key-pin"){Input{id:format!("service-route-pin-{index}"),label:"SHA-256 pin (hex)",value:form().routes[index].pin.clone(),onchange:move|value|form.write().routes[index].pin=value}}
                            if form().routes[index].transport=="insecure"{p{class:"notice error","Guest identity is not verified. Requires explicit host permission."}}
                        }
                    }else{p{if form().mode=="udp"{"Raw datagrams"}else{"TLS remains encrypted to the guest"}}}
                    if matches!(form().mode.as_str(),"http"|"https"){label{class:"switch-row",span{"WebSocket upgrades"}input{id:"service-route-websocket-{index}",class:"toggle-switch",r#type:"checkbox",role:"switch",checked:form().routes[index].websocket,onchange:move|event|form.write().routes[index].websocket=event.checked()}}}
                }
            }
        }}
    }
}
