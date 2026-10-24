use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource, Icon, Info, Notice};
use firemage_webui_provider_api::get;

/// `live` keeps the 2 s poll going; a finished run's output is fetched once.
#[component]
pub fn LogOutput(
    id: String,
    stream: String,
    #[props(default)] tabs: Option<Element>,
    #[props(default)] run: Option<String>,
    #[props(default = true)] live: bool,
    #[props(default)] tools: Option<Element>,
) -> Element {
    // A run-scoped log names its run in the page header; the VM-dir log covers the latest launch.
    let title = match (stream.as_str(), run.is_some()) {
        ("firecracker", false) => "Firecracker logs, latest launch",
        ("firecracker", true) => "Firecracker logs",
        _ => "Guest serial",
    };
    let copy_label = if stream == "firecracker" {
        "Copy Firecracker logs"
    } else {
        "Copy serial output"
    };
    let refresh_label = if stream == "firecracker" {
        "Refresh Firecracker logs"
    } else {
        "Refresh serial output"
    };
    let mut refresh = use_signal(|| 0u32);
    let mut legacy = use_signal(|| false);
    // The console opens at its end and keeps following it until the reader scrolls up.
    let mut follow = use_signal(|| true);
    let console_id = format!("serial-console-{stream}-{id}");
    let scrolled_id = console_id.clone();
    let follow_id = console_id.clone();
    let mut output = use_resource(move || {
        let _ = refresh();
        let selected = if legacy() {
            "legacy".to_owned()
        } else {
            stream.clone()
        };
        let id = id.clone();
        let scope = run
            .as_deref()
            .map(|run| format!("&run={}", firemage_webui_provider_api::encode(run)))
            .unwrap_or_default();
        async move { get(&format!("/v1/vms/{id}/logs?stream={selected}{scope}")).await }
    });
    use_future(move || async move {
        if !live {
            return;
        }
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            if !output.pending() {
                refresh += 1;
            }
        }
    });
    use_effect(move || {
        let _ = output.read();
        if *follow.peek() {
            scroll_to_end(&follow_id);
        }
    });
    rsx! {
        div { class: if tabs.is_some() { "sub-tab-bar" } else { "heading compact vm-tab-heading" },
            if let Some(tabs) = tabs.clone() { {tabs} }
            else { h3 { if legacy() { "Legacy combined output" } else { "{title}" } } }
            div { class: "serial-actions",
                if let Some(tools) = tools.clone() { {tools} }
                if tabs.is_some() {
                    Info { title: "Serial output", "Captured guest ttyS0 output, refreshed automatically. Programs must write to the guest console to appear here. Firecracker diagnostics have their own tab." }
                }
                button {
                    class: "icon-button", r#type: "button", title: refresh_label,
                    "aria-label": refresh_label, onclick: move |_| output.restart(),
                    Icon { name: "refresh" }
                }
                if let Some(Ok(value)) = output.read().as_ref() {
                    CopyButton { source: CopySource::Text(value["text"].as_str().unwrap_or_default().to_owned()), label: copy_label }
                }
            }
        }
        if tabs.is_some() && legacy() { h3 { "Legacy combined output" } }
        if let Some(Ok(value)) = output.read().as_ref() {
            if value["legacy_available"] == true {
                button { onclick: move |_| legacy.toggle(),
                    if legacy() { "Back to separate stream" } else { "View legacy combined output" }
                }
                if legacy() {
                    p { class: "muted small", "Earlier runs combined guest serial and Firecracker diagnostics. New capture separates them after the VM stops and starts." }
                }
            }
        }
        match output.read().as_ref() {
            Some(Ok(value)) => rsx! {
                pre { class: "console", id: "{console_id}",
                    onscroll: move |_| follow.set(is_at_end(&scrolled_id)),
                    r#"{value["text"].as_str().filter(|text| !text.is_empty()).unwrap_or("No output yet.")}"#
                }
                if let Some(stderr) = value["stderr"].as_str().filter(|text| !text.is_empty()) {
                    h3 { "Process stderr" }
                    div { class: "actions end", CopyButton { source: CopySource::Text(stderr.to_owned()), label: "Copy process stderr" } }
                    pre { class: "console", "{stderr}" }
                }
            },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
            None => rsx! { p { class: "muted", "Loading output…" } },
        }
    }
}

fn console(id: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

/// Within a line of the end counts as following, so a refresh that grows the log keeps up.
fn is_at_end(id: &str) -> bool {
    console(id).is_none_or(|el| el.scroll_top() + el.client_height() + 24 >= el.scroll_height())
}

fn scroll_to_end(id: &str) {
    if let Some(el) = console(id) {
        el.set_scroll_top(el.scroll_height());
    }
}
