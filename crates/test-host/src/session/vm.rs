//! Guest helpers on a session: define, act, wait, and read outputs and serial consoles.

use super::Session;
use anyhow::{Context, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

impl Session<'_> {
    /// Creates a VM from an API definition and tracks it for disposal.
    pub fn define(&self, definition: &Value) -> anyhow::Result<String> {
        let id = self.post("/v1/vms", definition)?["id"]
            .as_str()
            .context("created VM has no id")?
            .to_owned();
        self.track_vm(&id);
        Ok(id)
    }

    pub fn track_vm(&self, id: &str) {
        self.vms.borrow_mut().push(id.to_owned());
    }

    pub fn track_network(&self, name: &str) {
        self.networks.borrow_mut().push(name.to_owned());
    }

    /// A lifecycle action (`prepare`, `start`, `pause`, `resume`, `stop`); returns the VM.
    pub fn action(&self, vm: &str, action: &str) -> anyhow::Result<Value> {
        self.api()?.post_slow(
            &format!("/v1/vms/{vm}/actions"),
            &json!({"action": action}),
            Duration::from_secs(450),
        )
    }

    pub fn vm(&self, vm: &str) -> anyhow::Result<Value> {
        self.get(&format!("/v1/vms/{vm}"))
    }

    /// Waits for `state`; a `failed` VM ends the wait at once.
    pub fn wait_state(&self, vm: &str, state: &str, timeout: Duration) -> anyhow::Result<Value> {
        crate::wait::until(&format!("{vm} {state}"), timeout, || {
            let current = self.vm(vm)?;
            if current["state"] == "failed" {
                bail!("VM {vm} failed: {current}");
            }
            Ok((current["state"] == state).then_some(current))
        })
    }

    /// A file the guest wrote under `/firemage/output`, from its stopped disk.
    pub fn output(&self, vm: &str, name: &str) -> anyhow::Result<Vec<u8>> {
        let file = self.get(&format!("/v1/vms/{vm}/files?path=firemage/output/{name}"))?;
        let encoded = file["base64"]
            .as_str()
            .context("file response has no base64")?;
        Ok(base64::engine::general_purpose::STANDARD.decode(encoded)?)
    }

    /// The guest's serial log; Jobs log per run, and the latest run is read.
    pub fn console(&self, vm: &str) -> anyhow::Result<String> {
        let directory = self.data.join("vms").join(vm);
        let path = if self.vm(vm)?["spec"]["kind"] == "job" {
            let runs = self.get(&format!("/v1/vms/{vm}/runs"))?;
            match runs["runs"][0]["id"].as_str() {
                Some(run) => directory.join("runs").join(run).join("serial.log"),
                None => return Ok(String::new()),
            }
        } else {
            directory.join("serial.log")
        };
        Ok(std::fs::read(&path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default())
    }

    /// Waits until the serial console contains `marker`.
    pub fn wait_console(&self, vm: &str, marker: &str, timeout: Duration) -> anyhow::Result<()> {
        crate::wait::condition(&format!("{marker} on {vm}"), timeout, || {
            Ok(self.console(vm)?.contains(marker))
        })
    }

    /// Prints the server log tail and every tracked guest's console tail to stderr.
    pub fn diagnostics(&self) {
        let tail = |path: &std::path::Path| {
            std::fs::read(path)
                .map(|bytes| crate::process::tail(&bytes))
                .unwrap_or_default()
        };
        eprintln!(
            "--- {} server.log ---\n{}",
            self.directory.display(),
            tail(&self.directory.join("server.log"))
        );
        // The API names a Job's latest run; with the daemon down, the VM's own log stands in.
        for vm in self.vms.borrow().iter() {
            let console = self
                .console(vm)
                .map(|text| crate::process::tail(text.as_bytes()));
            let console = console
                .unwrap_or_else(|_| tail(&self.data.join("vms").join(vm).join("serial.log")));
            eprintln!("--- {vm} console ---\n{console}");
        }
    }
}
