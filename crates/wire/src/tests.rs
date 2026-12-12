//! Each secret-bearing wire type, formatted with `{:?}` while holding a sentinel, never prints it.
use crate::*;
use serde_json::{Value, json};

const SENTINEL: &str = "sentinel-0123456789abcdef";

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn assert_hidden(label: &str, printed: String) {
    assert!(!printed.contains(SENTINEL), "{label}: {printed}");
}

fn spec_json() -> Value {
    json!({
        "name": "vm", "userdata": SENTINEL, "metadata": {"token": SENTINEL},
        "environment": {"TOKEN": SENTINEL, "KEY": {"secret": "key"}},
        "files": [{"path": "/etc/app.conf", "content": SENTINEL}],
        "workload": {"command": ["/app", SENTINEL]},
        "web_terminal": {"command": ["/bin/sh", SENTINEL], "sessions": {"ops": {"command": [SENTINEL]}}},
        "rootfs": {"kind": "remote", "url": format!("https://h.test/d?sig={SENTINEL}"), "sha256": "00"},
    })
}

#[test]
fn vm_definitions_print_shape_only() {
    let spec: VmSpec = parse(spec_json());
    assert_hidden("VmSpec", format!("{spec:?}"));
    assert_hidden("EnvironmentValue", format!("{:?}", spec.environment));
    assert_hidden("BootFile", format!("{:?}", spec.files));
    assert_hidden("Workload", format!("{:?}", spec.workload));
    assert_hidden("WebTerminal", format!("{:?}", spec.web_terminal));
    let document: VmConfigDocument =
        parse(json!({"version": 1, "kernel_alias": null, "vm": spec_json()}));
    assert_hidden("VmConfigDocument", format!("{document:?}"));
    let import: VmConfigImport = parse(json!({"toml": SENTINEL, "name": null}));
    assert_hidden("VmConfigImport", format!("{import:?}"));
    let export: VmConfigExport = parse(json!({"toml": SENTINEL}));
    assert_hidden("VmConfigExport", format!("{export:?}"));
    let overrides: RunOverrides = parse(json!({
        "command": [SENTINEL], "environment": {"TOKEN": SENTINEL},
        "userdata": SENTINEL, "metadata": {"token": SENTINEL},
    }));
    assert_hidden("RunOverrides", format!("{overrides:?}"));
    assert_hidden(
        "VmAction::Start",
        format!(
            "{:?}",
            VmAction::Start {
                overrides: Some(overrides)
            }
        ),
    );
    let metadata = VmAction::Metadata {
        value: json!({"token": SENTINEL}),
    };
    assert_hidden("VmAction::Metadata", format!("{metadata:?}"));
    let plan = LaunchPlan {
        command: vec![],
        calls: vec![FirecrackerCall::put("/mmds", json!({"token": SENTINEL}))],
        seed: vec![],
    };
    assert_hidden("LaunchPlan", format!("{plan:?}"));
}

#[test]
fn terminal_shell_and_text_payloads_print_sizes_only() {
    let input: TerminalInput = parse(json!({"input": SENTINEL}));
    assert_hidden("TerminalInput", format!("{input:?}"));
    let session = WebShellSession {
        url: "/v1/vms/1/shell/connect".into(),
        ticket: SENTINEL.into(),
    };
    assert_hidden("WebShellSession", format!("{session:?}"));
    let request: ShellAttachRequest = parse(json!({"command": ["/bin/sh", "-c", SENTINEL]}));
    assert_hidden("ShellAttachRequest", format!("{request:?}"));
    let launch = WebTerminal::default().launch(&request, &[]).unwrap();
    assert_hidden("ShellLaunch", format!("{launch:?}"));
    let update: FileAssetTextUpdate = parse(json!({"content": SENTINEL}));
    assert_hidden("FileAssetTextUpdate", format!("{update:?}"));
    let text: EditableText = parse(json!({"content": SENTINEL, "line_endings": "lf"}));
    assert_hidden("EditableText", format!("{text:?}"));
}
