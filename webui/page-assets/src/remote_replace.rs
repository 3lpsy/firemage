use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{FileAsset, FileAssetImport, OutboundConnection};

#[component]
pub fn RemoteReplace(
    asset: FileAsset,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let usage = crate::credential_usage::use_credential_usage(asset.id.clone());
    let filename = use_signal(|| asset.filename.clone());
    let url = use_signal(String::new);
    let sha = use_signal(String::new);
    let mut connection = use_signal(|| Some(OutboundConnection::direct()));
    let source_auth = use_signal(crate::source::SourceForm::default);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let path = format!("/v1/assets/{}/import", encode(&asset.id));
    let source_path = format!("/v1/assets/{}/source", encode(&asset.id));
    let owner = text(&auth.session.read()["user"], "id");
    rsx! { Modal { title: "Replace asset from URL", onclose: move |_| { if !busy() { onclose.call(()); } },
        form { onsubmit: move |event| {
            event.prevent_default(); if busy() || !crate::credential_usage::is_unreferenced(usage) { return; }
            let source_auth = match source_auth.read().body().and_then(|body| serde_json::from_value(body["auth"].clone()).map_err(|error| error.to_string())) { Ok(value) => value, Err(message) => { error.set(message); return; } };
            let input = FileAssetImport { alias: asset.alias.clone(), filename: filename(), url: url(), sha256: (!sha().trim().is_empty()).then(||sha().trim().to_owned()), connection: connection(), auth: source_auth };
            if let Err(message) = input.validate() { error.set(message.to_string()); return; }
            let body = match serde_json::to_value(input) { Ok(body) => body, Err(message) => { error.set(message.to_string()); return; } };
            let path = path.clone(); busy.set(true); error.set(String::new());
            spawn(async move { match request("PUT", &path, Some(body), &auth.csrf()).await { Ok(_) => onsaved.call(()), Err(message) => error.set(message) } busy.set(false); });
        },
            Notice { message: error() }
            crate::credential_usage::CredentialUsage { usage }
            ResourceSourceDetails { path: source_path, href: "#assets" }
            p { class: "small muted", "Enter the complete URL and choose a connection for this replacement. Running VMs keep their current bytes until their next start." }
            Field { id: "asset-replace-url", label: "Asset HTTPS URL", value: url, required: true, disabled: busy() }
            Field { id: "asset-replace-filename", label: "Filename", value: filename, required: true, disabled: busy() }
            Field { id: "asset-replace-sha", label: "SHA-256 (optional)", value: sha, disabled: busy() }
            ResourceConnectionField { id: "asset-replace-connection", owner, value: connection(), onchange: move |value| connection.set(Some(value)), disabled: busy() }
            crate::source::AuthFields { form: source_auth, disabled: busy() }
            div { class: "actions end",
                button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                button { r#type: "submit", class: "primary", disabled: busy() || !crate::credential_usage::is_unreferenced(usage), if busy() { "Downloading…" } else { "Replace from URL" } }
            }
        }
    } }
}
