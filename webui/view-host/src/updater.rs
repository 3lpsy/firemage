use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Modal, Notice};
use firemage_webui_provider_api::{get, request, request_status, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub(crate) fn Updater() -> Element {
    let auth = use_auth();
    let mut release = use_signal(|| Value::Null);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut installing = use_signal(|| false);
    let mut installed = use_signal(|| false);
    let mut outcome = use_signal(|| Value::Null);
    let mut show_outcome = use_signal(|| false);
    use_future(move || async move {
        if let Ok(status) = get("/v1/host/updates/status").await {
            outcome.set(status["last_update"].clone());
        }
        loop {
            gloo_timers::future::TimeoutFuture::new(3000).await;
            if release.peek()["available"] == true
                && !installing()
                && !installed()
                && let Ok(value) = get("/v1/host/updates/status").await
            {
                outcome.set(value["last_update"].clone());
                release.set(value);
            }
        }
    });
    rsx! {
        button { disabled: busy(), onclick: move |_| {
            busy.set(true); error.set(String::new()); installed.set(false);
            spawn(async move {
                match request("POST","/v1/host/updates/check",Some(json!({})),&auth.csrf()).await {
                    Ok(value) => { if value["available"] == true { release.set(value); } }
                    Err(message) => error.set(message),
                }
                busy.set(false);
            });
        }, if busy() { "Checking…" } else { "Check for updates" } }
        if outcome().is_object() {
            button { class: "icon-button", title: "Last update", "aria-label": "Last update", onclick: move |_| show_outcome.set(true), Icon { name: "info", size: 16 } }
        }
        if show_outcome() {
            Modal { title: "Last update", onclose: move |_| show_outcome.set(false),
                p { {format!("Version {}: {}", text(&outcome(),"version"), text(&outcome(),"phase"))} }
                p { {text(&outcome(),"message")} }
            }
        }
        if release()["available"] == true {
            Modal { title: "Update Firemage", onclose: move |_| { if !installing() { release.set(Value::Null); error.set(String::new()); } },
                div { class: "update-version", style: "display:flex;gap:2rem;flex-wrap:wrap;margin-bottom:1rem",
                    div { span { class: "small muted", "Installed" } p { "{text(&release(),\"current_version\")}" } }
                    div { span { class: "small muted", "Available" } p { "{text(&release(),\"version\")}" } }
                }
                Notice { message: error() }
                if installed() {
                    p { role: "status", "Firemage updated successfully." }
                } else if installing() {
                    p { role: "status", "Updating Firemage. Waiting for the server to restart…" }
                } else {
                    h3 { "Release notes" }
                    if let Some(notes) = release()["notes"].as_str() {
                        div { class: "release-notes", style: "max-height:45vh;overflow:auto;overflow-wrap:anywhere",
                            for line in notes.lines() {
                                if let Some(heading) = line.strip_prefix("### ").or_else(|| line.strip_prefix("## ")).or_else(|| line.strip_prefix("# ")) {
                                    h4 { "{heading}" }
                                } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                                    p { "• {item}" }
                                } else if !line.is_empty() { p { "{line}" } }
                            }
                        }
                    } else {
                        p { "Could not load release notes. " a { href: text(&release(),"releases_url"), target: "_blank", rel: "noopener noreferrer", "Check the releases page" } }
                    }
                    for reason in release()["blocked"].as_array().into_iter().flatten() {
                        p { class: "small muted", "{reason.as_str().unwrap_or_default()}" }
                    }
                }
                p { class: "small muted", "The server restarts after updating." }
                footer { class: "actions",
                    button { disabled: installing(), onclick: move |_| { release.set(Value::Null); error.set(String::new()); }, "Close" }
                    if !installed() { button { class: "primary", disabled: installing() || release()["blocked"].as_array().is_none_or(|rows| !rows.is_empty()),
                        onclick: move |_| {
                            installing.set(true); error.set(String::new());
                            let selected = release();
                            spawn(async move {
                                let result = request_status("POST","/v1/host/updates/install",Some(json!({"release_id":selected["release_id"]})),&auth.csrf(),None).await;
                                if let Err(failure) = result && !failure.is_transport() { error.set(failure.to_string()); installing.set(false); return; }
                                for _ in 0..60 {
                                    gloo_timers::future::TimeoutFuture::new(2000).await;
                                    if let Ok(status) = get("/v1/host/updates/status").await {
                                        outcome.set(status["last_update"].clone());
                                        if status["last_update"]["phase"] == "failed" && status["last_update"]["version"] == selected["version"] {
                                            error.set(text(&status["last_update"],"message")); installing.set(false); return;
                                        }
                                    }
                                    if let Ok(host) = get("/v1/host").await && host["version"] == selected["version"] {
                                        installed.set(true); installing.set(false); return;
                                    }
                                }
                                error.set("The server has not confirmed the new version. Reconnect and check Host before retrying.".into());
                                installing.set(false);
                            });
                        }, "Update" } }
                }
            }
        } else if !error().is_empty() {
            Modal { title: "Check for updates", onclose: move |_| error.set(String::new()), Notice { message: error() } }
        }
    }
}
