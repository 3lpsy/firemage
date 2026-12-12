use crate::{
    controls::{Input, SecretChoice},
    form::{IdentityForm, ServiceForm},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;
use serde_json::Value;

#[component]
pub fn IdentityFields(
    mut form: Signal<ServiceForm>,
    secrets: Vec<Value>,
    onrefresh: EventHandler<()>,
) -> Element {
    rsx! {
        div{class:"heading compact",p{class:"small muted","Each hostname selects its certificate and key. Every route hostname must be covered."}button{r#type:"button",disabled:form().identities.len()>=32,onclick:move|_|form.write().identities.push(IdentityForm::default()),"+ Add certificate"}}
        for index in 0..form.read().identities.len(){div{class:"service-identity",
            div{class:"service-row-heading",h3{"Certificate {index+1}"}button{r#type:"button",class:"icon-button danger subtle",disabled:form().identities.len()==1,"aria-label":"Remove certificate {index+1}",onclick:move|_|{form.write().identities.remove(index);},Icon{name:"close"}}}
            Input{id:format!("service-cert-hosts-{index}"),label:"Hostnames (comma separated)",value:form().identities[index].hostnames.clone(),placeholder:"app.example.com",onchange:move|value|form.write().identities[index].hostnames=value}
            div{class:"service-two-columns",
                SecretChoice{id:format!("service-cert-{index}"),label:"Certificate secret",value:form().identities[index].certificate.clone(),secrets:secrets.clone(),onrefresh,onchange:move|value|form.write().identities[index].certificate=value}
                SecretChoice{id:format!("service-key-{index}"),label:"Private key secret",value:form().identities[index].private_key.clone(),secrets:secrets.clone(),onrefresh,onchange:move|value|form.write().identities[index].private_key=value}
            }
        }}
    }
}
