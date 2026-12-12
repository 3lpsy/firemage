use super::invocation::{Invocation, forward, run};
use anyhow::{Context, ensure};
use std::process::ExitCode;

/// `ip` lists `links.json`; `nft` runs for real with the TAP's name swapped for `lo`, and a
/// script fails while `reject-write` exists.
pub fn guard(call: &Invocation) -> anyhow::Result<ExitCode> {
    let words = call.words();
    if call.tool == "ip" {
        ensure!(words.contains(&"show"), "unexpected ip call {words:?}");
        if words.ends_with(&["link", "show"]) {
            println!("{}", std::fs::read_to_string(call.root.join("links.json"))?);
        } else {
            println!("[]");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let script = call.script()?;
    if script.is_some() && call.root.join("reject-write").exists() {
        return Ok(ExitCode::FAILURE);
    }
    let script = match script {
        Some(script) => {
            let tap = std::fs::read_to_string(call.root.join("tap")).context("tap name")?;
            Some(script.replace(&format!("\"{tap}\""), "\"lo\""))
        }
        None => None,
    };
    let output = run("nft", &call.args, script.as_deref())?;
    forward(&output, &output.stdout)
}
