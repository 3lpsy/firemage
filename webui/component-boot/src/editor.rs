use crate::files::{FileFields, prepare};
use crate::userdata::{UserdataSource, apply_userdata};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{text, update_vm};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub fn BootEditor(
    vm: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
    #[props(default)] onapply: Option<EventHandler<Value>>,
    #[props(default)] userdata_only: bool,
) -> Element {
    let auth = use_auth();
    let vm = use_signal(|| vm).read().clone();
    let mut files = use_signal(|| {
        vm["spec"]["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|file| {
                let mut file = file.clone();
                file["_mode"] = json!(format!("{:04o}", file["mode"].as_u64().unwrap_or(420)));
                file
            })
            .collect::<Vec<_>>()
    });
    let attachments =
        use_signal(|| firemage_webui_component_asset_attachments::from_spec(&vm["spec"]));
    let userdata = use_signal(|| text(&vm["spec"], "userdata"));
    let userdata_asset = use_signal(|| text(&vm["spec"], "userdata_asset"));
    let userdata_refresh = use_signal(|| {
        serde_json::from_value::<firemage_wire::AssetRefreshPolicy>(
            vm["spec"]["userdata_asset_refresh"].clone(),
        )
        .unwrap_or_default()
    });
    let from_asset = use_signal(|| vm["spec"]["userdata_asset"].is_string());
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let reading = use_signal(|| false);
    rsx! {
        Modal { title: if userdata_only { "Edit userdata" } else { "Configure boot inputs" }, onclose: move |_| { if !busy() && !reading() { onclose.call(()); } },
            form { class: "modal-form", onsubmit: move |event| {
                event.prevent_default();
                if busy() || reading() { return; }
                let mut spec = vm["spec"].clone();
                if !userdata_only {
                let prepared = match files.read().iter().enumerate().map(|(index,file)| prepare(file,index)).collect::<Result<Vec<_>,_>>() {
                    Ok(files) => files, Err(message) => { error.set(message); return; }
                };
                let attached = match firemage_webui_component_asset_attachments::attachments(&attachments.read()) {
                    Ok(value) => value, Err(message) => { error.set(message); return; }
                };
                let secrets = match firemage_webui_component_asset_attachments::secret_attachments(&attachments.read()) {
                    Ok(value) => value, Err(message) => { error.set(message); return; }
                };
                spec["files"] = json!(prepared);
                spec["attachments"] = json!(attached);
                spec["secret_attachments"] = json!(secrets);
                }
                if let Err(message) = apply_userdata(&mut spec, from_asset(), &userdata(), &userdata_asset(), false) { error.set(message); return; }
                if from_asset() { spec["userdata_asset_refresh"] = json!(userdata_refresh()); }
                if let Some(onapply) = onapply { onapply.call(spec); return; }
                let vm = vm.clone();
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match update_vm(&vm, spec, &auth.csrf()).await {
                        Ok(_) => onsaved.call(()), Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                div { class: "modal-form-body",
                    fieldset { class: "bare-fieldset", disabled: busy() || reading(),
                    Notice { message: error() }
                    VmUpdateHint { vm: vm.clone(), field: if userdata_only { "userdata" } else { "files" }, restart: true }
                    if !userdata_only {
                    firemage_webui_component_asset_attachments::Attachments { value: attachments }
                    p { class: "small muted", "Copy files into the guest. No host directories are shared." }
                    for index in 0..files.read().len() { FileFields { files, index, error, reading } }
                    button { r#type: "button", onclick: move |_| files.write().push(json!({"path":"","destination":"","content":"","encoding":"utf8","uid":0,"gid":0,"_mode":"0644"})), "+ Add boot file" }
                    }
                    div { class: "egress-section",
                        div { class: "heading compact vm-tab-heading",
                            h3 { "Userdata"
                                Info { title: "Userdata execution order", "Userdata is a shell script run after networking, environment variables, and file copies are ready. The OCI guest runs it using /bin/sh. Custom images must implement the seed initialization sequence. Use secret environment references instead of putting credentials in this script." }
                            }
                            if !from_asset() { div { class: "actions", CopyButton { source: CopySource::Text(userdata()), label: "Copy userdata input" } } }
                        }
                    }
                    UserdataSource { id: "boot-userdata", script: userdata, asset: userdata_asset, refresh: userdata_refresh, from_asset, show_legend: false, new_tab: true }
                    }
                }
                if onapply.is_some() { p { class: "small muted", "Applied changes are saved when you submit the VM form." } }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy() || reading(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || reading(), if onapply.is_some() { "Apply to draft" } else if userdata_only { "Save userdata" } else { "Save boot inputs" } }
                }
            }
        }
    }
}
