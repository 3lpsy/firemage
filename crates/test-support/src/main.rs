mod mount_guest;
mod process;
mod tools;
mod vmm;

use std::{path::Path, process::ExitCode};

const USAGE: &str =
    "usage: firemage-test-support <vmm-oneshot|vmm-seed|vmm-api|mount-guest> [args...]";

fn main() -> ExitCode {
    let mut argv = std::env::args();
    let invoked = argv.next().unwrap_or_default();
    let args: Vec<String> = argv.collect();
    // Symlinked as `ip` or `nft`, it answers as the fake tools its directory names.
    let tool = Path::new(&invoked)
        .file_name()
        .and_then(|name| name.to_str());
    if let Some(tool @ ("ip" | "nft")) = tool {
        return report(tool, tools::run(&invoked, &args));
    }
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let result = match command.as_str() {
        "vmm-oneshot" => vmm::oneshot(rest),
        "vmm-seed" => vmm::seed(rest),
        "vmm-api" => vmm::api(rest),
        "mount-guest" => mount_guest::run(rest),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    report(command, result)
}

fn report(name: &str, result: anyhow::Result<ExitCode>) -> ExitCode {
    result.unwrap_or_else(|error| {
        eprintln!("{name}: {error:#}");
        ExitCode::FAILURE
    })
}
