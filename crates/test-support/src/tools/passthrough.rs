use super::invocation::{Invocation, forward, run};
use anyhow::{Context, ensure};
use serde_json::{Value, json};
use std::process::ExitCode;

const TAP: &str = "fm0123456789";

/// Runs and logs the real `ip` or `nft` in the test's namespace, reporting its dummy link as the
/// TAP device a guest would have.
pub fn passthrough(call: &Invocation) -> anyhow::Result<ExitCode> {
    let script = call.script()?;
    call.record(script.as_deref())?;
    let output = run(&call.tool, &call.args, script.as_deref())?;
    let words = call.words();
    if !(output.status.success()
        && call.tool == "ip"
        && words.contains(&"link")
        && words.contains(&"show"))
    {
        return forward(&output, &output.stdout);
    }
    let mut links: Value = serde_json::from_slice(&output.stdout)?;
    for link in links.as_array_mut().context("link list")? {
        if link["ifname"] == TAP {
            ensure!(link["linkinfo"]["info_kind"] == "dummy", "{link}");
            link["linkinfo"] = json!({"info_kind": "tun", "info_data": {"type": "tap"}});
        }
    }
    forward(&output, links.to_string().as_bytes())
}
