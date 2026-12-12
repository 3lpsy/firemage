use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource, Icon, Info, Notice};
use firemage_webui_component_log_view::{Edge, Follow, LogFrame, save_text};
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
    let (copy_label, refresh_label, download_label) = if stream == "firecracker" {
        (
            "Copy Firecracker logs",
            "Refresh Firecracker logs",
            "Download Firecracker logs",
        )
    } else {
        (
            "Copy serial output",
            "Refresh serial output",
            "Download serial output",
        )
    };
    let filename = format!("{stream}-{id}.log");
    let mut refresh = use_signal(|| 0u32);
    let mut legacy = use_signal(|| false);
    let mut follow = use_signal(Follow::default);
    let mut seen_lines = use_signal(|| None::<usize>);
    let console_id = format!("serial-console-{stream}-{id}");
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
    let text = match output.read().as_ref() {
        Some(Ok(value)) => value["text"].as_str().unwrap_or_default().to_owned(),
        _ => String::new(),
    };
    let lines = text.lines().count();
    // Lines that arrive while the reader is scrolled away feed the footer's "N new".
    use_effect(use_reactive((&lines,), move |(lines,)| {
        if let Some(before) = *seen_lines.peek() {
            follow.write().on_arrivals(lines.saturating_sub(before));
        }
        seen_lines.set(Some(lines));
    }));
    let download_text = text.clone();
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
                if let Some(Ok(_)) = output.read().as_ref() {
                    CopyButton { source: CopySource::Text(text.clone()), label: copy_label }
                    button { r#type: "button", title: download_label, "aria-label": download_label,
                        onclick: move |_| { let _ = save_text(&filename, &download_text); },
                        Icon { name: "download", size: 16 } "Download"
                    }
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
                LogFrame { id: console_id.clone(), edge: Edge::Bottom, follow, revision: text.len() as u64,
                    count: if lines == 1 { "1 line".to_owned() } else { format!("{lines} lines") },
                    pre { class: "console",
                        if text.is_empty() { "No output yet." } else { "{text}" }
                    }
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
