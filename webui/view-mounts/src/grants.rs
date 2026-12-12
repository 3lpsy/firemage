use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};
#[component]
pub fn Grants(row: Value, onchanged: EventHandler<()>, children: Element) -> Element {
    let auth = use_auth();
    let owned = auth.session.read()["user"]["id"] == row["owner_id"];
    let can_manage = auth.is_admin() && owned;
    let form_id = format!("mount-grant-{}", text(&row, "id"));
    let mut user = use_signal(String::new);
    let mut write = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let users = use_resource(move || async move {
        if can_manage {
            get("/v1/users").await
        } else {
            Ok(json!([]))
        }
    });
    rsx! {
        div { class:"heading",
            h2 { {text(&row,"name")} }
            if can_manage { div { class:"actions",
                button { r#type:"submit", form:form_id.clone(), disabled:busy()||user().is_empty(), "Grant access" }
                {children}
            }}
        }
        section { h3 { "Sharing" }
            Notice { message:error() }
            if row["grants"].as_array().is_none_or(Vec::is_empty) { p {class:"muted",if owned { "No sharing grants. Only you can attach this mount." } else { "This mount is shared with you. Sharing is managed by its owner." }} }
            for grant in row["grants"].as_array().into_iter().flatten() {
                div {class:"actions",
                    span { class:"mono",r#"{text(grant,"user_id")}"# }
                    span { if grant["write"]==true {"Read and write"} else {"Read only"} }
                    if can_manage { button {class:"danger subtle",disabled:busy(),onclick:{let id=text(&row,"id");let user=text(grant,"user_id");move |_|{busy.set(true);let path=format!("/v1/mounts/{}/grants/{}",encode(&id),encode(&user));spawn(async move{match request("DELETE",&path,None,&auth.csrf()).await {Ok(_)=>onchanged.call(()),Err(e)=>error.set(e)};busy.set(false);});}},"Revoke"} }
                }
            }
            if can_manage {
                form {id:form_id,class:"actions",onsubmit:move |event|{event.prevent_default();if busy()||user().is_empty(){return;}busy.set(true);let path=format!("/v1/mounts/{}/grants",encode(&text(&row,"id")));let body=json!({"user_id":user(),"write":write()});spawn(async move{match request("PUT",&path,Some(body),&auth.csrf()).await{Ok(_)=>onchanged.call(()),Err(e)=>error.set(e)};busy.set(false);});},
                    div {class:"field",label {r#for:"mount-grant-user", "User"}
                        firemage_webui_component_controls::ResourceSelect { id:"mount-grant-user", value:user(), placeholder:"Choose a user", disabled:busy(),
                            options:users.read().as_ref().and_then(|r|r.as_ref().ok()).and_then(Value::as_array).into_iter().flatten().map(|row|(text(row,"id"),text(row,"username"))).collect(),
                            onchange:move|id|user.set(id),
                        }
                    }
                    label {class:"field",span {"Access"}select {id:"mount-grant-access",value:if write(){"write"}else{"read"},onchange:move|e|write.set(e.value()=="write"),option {value:"read",selected:!write(),"Read only"}option {value:"write",selected:write(),"Read and write"}}}
                }
            }
        }
    }
}
