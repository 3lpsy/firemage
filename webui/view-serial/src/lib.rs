mod logs;
mod terminal;

use dioxus::prelude::*;
use serde_json::Value;

/// `run` binds the output to one Job run; `None` reads the VM directory or the latest run.
/// `tools` (a Job's run picker) joins the toolbar actions.
#[component]
pub fn Serial(
    vm: Value,
    #[props(default)] run: Option<String>,
    #[props(default = true)] live: bool,
    #[props(default)] tools: Option<Element>,
) -> Element {
    let id = vm["id"].as_str().unwrap_or_default().to_owned();
    let enabled = vm["spec"]["terminal"].as_bool().unwrap_or(false) && live;
    let mut terminal = use_signal(|| false);
    let tty = terminal() && enabled;
    let tabs = rsx! {
        div { class: "tabs",
            button { class: if !tty { "active" }, onclick: move |_| terminal.set(false), "Serial output" }
            button { class: if tty { "active" }, disabled: !enabled,
                title: if enabled { "Guest ttyS0 stream" } else if !live { "Terminal input is only available while the run is live." } else { "Enable guest serial input in VM configuration." },
                onclick: move |_| terminal.set(true), "TTY Stream"
            }
        }
    };
    rsx! {
        style { {include_str!("serial.css")} }
        if tty {
            for id in [id] {
                terminal::TerminalPane { key: "terminal-{id}", id, tabs: tabs.clone() }
            }
        } else {
            for id in [id] {
                logs::LogOutput { key: "serial-{id}-{run:?}", id, stream: "serial", tabs: Some(tabs.clone()), run: run.clone(), live, tools: tools.clone() }
            }
        }
    }
}

/// `live` follows the run like `Serial`; a finished run's logs are fetched once.
#[component]
pub fn FirecrackerLogs(
    id: String,
    #[props(default)] run: Option<String>,
    #[props(default = true)] live: bool,
) -> Element {
    rsx! {
        style { {include_str!("serial.css")} }
        for id in [id] { logs::LogOutput { key: "firecracker-{id}-{run:?}", id, stream: "firecracker", run: run.clone(), live } }
    }
}
