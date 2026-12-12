use super::{invocation::Invocation, recovery_ip, recovery_nft};
use anyhow::Context;
use serde_json::{Map, Value};
use std::{path::Path, process::ExitCode};

/// Stateful `ip` and `nft` for routing recovery tests: `state.json` beside the tool stands in for
/// the kernel's link, addresses, routes, rules, neighbours and nftables tables.
pub fn recovery(call: &Invocation) -> anyhow::Result<ExitCode> {
    let mut state: Value = serde_json::from_slice(&std::fs::read(call.root.join("state.json"))?)?;
    let script = call.script()?;
    call.record(script.as_deref())?;
    let failure = match (call.tool.as_str(), script) {
        ("nft", Some(script)) => recovery_nft::apply(&mut state, &script).map(|()| None)?,
        ("nft", None) => recovery_nft::inspect(&state, &call.words()).map(|()| None)?,
        _ => recovery_ip::apply(&mut state, call)?,
    };
    if let Some(code) = failure {
        return Ok(code);
    }
    save(&call.root, &state)?;
    Ok(ExitCode::SUCCESS)
}

pub fn save(root: &Path, state: &Value) -> anyhow::Result<()> {
    std::fs::write(root.join("state.json"), state.to_string())?;
    Ok(())
}

pub fn link(state: &mut Value) -> anyhow::Result<&mut Map<String, Value>> {
    state["link"].as_object_mut().context("no link")
}

/// Python-style truthiness, as the state's optional failure switches are written.
pub fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}
