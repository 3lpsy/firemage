//! Firemage's acceptance harness, run by forge-ci's `test-acceptance` gate in a disposable
//! FlanForge Linux guest with nested KVM. Three entry points share this one static binary:
//! the bundle harness (`--request`), the root session it starts through `sudo`, and the probe
//! the guests run, installed as `fm-probe`.

mod cases;
mod lane;
mod probe;
mod root;
mod servers;

use std::{ffi::OsString, path::Path, process::ExitCode};

fn main() -> ExitCode {
    dispatch(std::env::args_os().collect())
}

/// Routes on the program name first: guests run this binary as `fm-probe ARGS`.
pub fn dispatch(argv: Vec<OsString>) -> ExitCode {
    let Ok(argv) = argv
        .into_iter()
        .map(OsString::into_string)
        .collect::<Result<Vec<_>, _>>()
    else {
        return usage();
    };
    let Some((program, arguments)) = argv.split_first() else {
        return usage();
    };
    if Path::new(program)
        .file_name()
        .is_some_and(|name| name == "fm-probe")
    {
        return probe::run(arguments);
    }
    match arguments.split_first() {
        Some((flag, [path])) if flag == "--request" => lane::run(Path::new(path)),
        Some((command, rest)) if command == "session" => root::run(rest),
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: firemage-acceptance --request PATH");
    ExitCode::from(2)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_hw;
#[cfg(test)]
mod tests_net;
#[cfg(test)]
mod tests_oci;
