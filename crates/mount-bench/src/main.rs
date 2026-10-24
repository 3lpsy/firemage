mod command;
mod config;
mod endpoint;
mod engine;
#[cfg(test)]
#[path = "tests/engine_tests.rs"]
mod engine_tests;
mod fault;
mod input;
mod json;
mod object_source;
#[cfg(test)]
#[path = "tests/object_source_tests.rs"]
mod object_source_tests;
mod process;
mod progress;
mod session;
mod timer;
mod timing;
mod worker;

use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
};

fn emit(value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > 1_048_576 {
        return Err(io::Error::other("benchmark reply exceeds limit"));
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&bytes)?;
    stdout.write_all(b"\n")?;
    stdout.flush()
}
fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [worker] if worker == "--internal-mount-worker" => firemage_mount_worker::run_inherited(),
        [endpoint, path, index] if endpoint == "--endpoint" => {
            let config = config::Config::load(Path::new(path))?;
            fault::install(&config)?;
            endpoint::serve(config, index.parse().map_err(io::Error::other)?)
        }
        [session, path] if session == "--session" => {
            let path = Path::new(path).canonicalize()?;
            let config = config::Config::load(&path)?;
            fault::install(&config)?;
            let mut session = session::Session::open(config, path)?;
            emit(&session.hello())?;
            let stdin = io::stdin();
            let mut stdin = stdin.lock();
            while let Some(bytes) = input::line(&mut stdin)? {
                let request = command::Request::parse(&bytes)?;
                let shutdown = matches!(request.command, command::Command::Shutdown);
                let response = match session.execute(&request.id, request.command) {
                    Ok(result) => json!({"id":request.id,"ok":true,"result":result}),
                    Err(error) => json!({"id":request.id,"ok":false,"error":error.to_string()}),
                };
                emit(&response)?;
                if shutdown {
                    break;
                }
            }
            Ok(())
        }
        _ => Err(io::Error::other(
            "usage: firemage-mount-bench --session CONFIG",
        )),
    }
}
fn main() {
    if let Err(error) = run() {
        eprintln!("mount benchmark: {error}");
        std::process::exit(1);
    }
}
