use super::http::{self, Reply};
use crate::process::option;
use anyhow::{Context, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    os::unix::{fs::MetadataExt, net::UnixListener},
    process::ExitCode,
};

/// Holds the seed drive open from configuration and records, at InstanceStart, the inode and
/// digest it would boot to `<socket>.seed.json`.
pub fn seed(args: &[String]) -> anyhow::Result<ExitCode> {
    let socket = option(args, "--api-sock")?.to_owned();
    let listener = UnixListener::bind(&socket)?;
    let mut seed: Option<File> = None;
    let mut is_started = false;
    http::serve(listener, |request| {
        if request.method == "PUT" && request.path == "/drives/seed" {
            let drive = request.json()?;
            let path = drive["path_on_host"].as_str().context("seed path")?;
            seed = Some(File::open(path)?);
        }
        if request.method == "PUT" && request.path == "/actions" {
            ensure!(request.json()?["action_type"] == "InstanceStart");
            let file = seed.as_mut().context("start before the seed drive")?;
            file.rewind()?;
            let mut content = Vec::new();
            file.read_to_end(&mut content)?;
            let observation = json!({
                "pid": std::process::id(),
                "inode": file.metadata()?.ino(),
                "sha256": hex::encode(Sha256::digest(&content)),
            });
            std::fs::write(format!("{socket}.seed.json"), observation.to_string())?;
            is_started = true;
        }
        Ok(Reply::ok(if request.path == "/" {
            json!({"state": if is_started { "Running" } else { "Not started" }})
        } else {
            Value::Null
        }))
    })
}
