use super::invocation::Invocation;
use anyhow::ensure;
use serde_json::{Value, json};
use std::process::ExitCode;

/// Logs every call to `commands`; a failed `tuntap add` leaves a foreign empty TAP behind that
/// later `link show` calls report until `link delete`.
pub fn creation(call: &Invocation) -> anyhow::Result<ExitCode> {
    let line: Vec<Value> = std::iter::once(&call.tool)
        .chain(&call.args)
        .map(|word| json!(word))
        .collect();
    call.append("commands", &Value::Array(line))?;
    let foreign = call.root.join("foreign-tap");
    let words = call.words();
    if call.tool == "nft" {
        ensure!(
            words == ["-j", "list", "ruleset"],
            "unexpected nft call {words:?}"
        );
        println!(r#"{{"nftables":[]}}"#);
    } else if words.starts_with(&["tuntap", "add"]) {
        std::fs::write(&foreign, "operator-created-empty-tap")?;
        eprintln!("RTNETLINK answers: File exists");
        return Ok(ExitCode::from(2));
    } else if words.starts_with(&["link", "delete"]) {
        std::fs::remove_file(&foreign)?;
    } else if words.ends_with(&["link", "show"]) && foreign.exists() {
        let link = json!({"ifname": "fm0123456789", "ifindex": 17, "flags": [],
            "linkinfo": {"info_kind": "tun", "info_data": {"type": "tap"}}});
        println!("{}", json!([link]));
    } else {
        println!("[]");
    }
    Ok(ExitCode::SUCCESS)
}
