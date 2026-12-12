use super::{creation, guard, invocation::Invocation, passthrough, recovery};
use anyhow::{Context, bail};
use firemage_test_support::TOOLS_FIXTURE;
use std::process::ExitCode;

/// Runs one `ip` or `nft` call as the fixture `install_network_tools` named beside the link.
pub fn run(invoked: &str, args: &[String]) -> anyhow::Result<ExitCode> {
    let call = Invocation::new(invoked, args)?;
    let fixture = std::fs::read_to_string(call.root.join(TOOLS_FIXTURE))
        .with_context(|| format!("missing {TOOLS_FIXTURE} beside the tool"))?;
    match fixture.trim() {
        "recovery" => recovery::recovery(&call),
        "passthrough" => passthrough::passthrough(&call),
        "guard" => guard::guard(&call),
        "creation" => creation::creation(&call),
        other => bail!("unknown fake tools {other:?}"),
    }
}
