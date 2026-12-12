use crate::support::inputs::{browser_path, driver_program};
use crate::support::process::{Processes, free_port, guarded, logged, ready};
use anyhow::{Context, Result};
use std::path::Path;
use thirtyfour::prelude::*;

pub(crate) async fn start(
    client: &reqwest::Client,
    processes: &mut Processes,
    results: &Path,
    profile: &Path,
    name: &str,
    with_oidc: bool,
) -> Result<WebDriver> {
    let browser = std::env::var("FIREMAGE_E2E_BROWSER").unwrap_or_else(|_| "chromium".into());
    anyhow::ensure!(
        matches!(browser.as_str(), "chromium" | "firefox"),
        "FIREMAGE_E2E_BROWSER must be chromium or firefox"
    );
    let firefox = browser == "firefox";
    let (driver, program) = driver_program(firefox);
    let port = free_port()?;
    let driver_url = format!("http://127.0.0.1:{port}");
    let mut command = guarded(&program);
    if firefox {
        command.args(["--port", &port.to_string()]);
    } else {
        command.arg(format!("--port={port}"));
        command.arg("--allowed-ips=127.0.0.1");
        // Chromium's own output names the reason when it exits during session start.
        command.arg("--enable-chrome-logs");
    }
    let log = results.join(format!("{name}-{driver}.log"));
    processes.0.push(logged(&mut command, log.clone())?);
    ready(
        client,
        &format!("{driver_url}/status"),
        processes
            .0
            .last_mut()
            .context("driver process is missing")?,
    )
    .await?;
    let caps: thirtyfour::Capabilities = if firefox {
        let mut caps = DesiredCapabilities::firefox();
        caps.set_headless()?;
        caps.accept_insecure_certs(with_oidc)?;
        if let Ok(path) = std::env::var("FIREMAGE_E2E_BROWSER_PATH") {
            caps.set_firefox_binary(&path)?;
        }
        caps.into()
    } else {
        let mut caps = DesiredCapabilities::chrome();
        for arg in [
            "--headless=new",
            "--no-sandbox",
            "--disable-dev-shm-usage",
            "--disable-gpu",
            "--window-size=1440,1000",
            "--no-proxy-server",
        ] {
            caps.add_arg(arg)?;
        }
        // An explicit profile keeps Chromium off a home directory the runner may not provide.
        caps.add_arg(&format!("--user-data-dir={}", profile.display()))?;
        caps.accept_insecure_certs(with_oidc)?;
        if let Some(path) = browser_path() {
            caps.set_binary(&path)?;
        }
        caps.into()
    };
    WebDriver::new(&driver_url, caps).await.with_context(|| {
        format!(
            "start desktop {browser} session; {driver} log tail:\n{}",
            log_tail(&log)
        )
    })
}

// CI keeps only the test output, so a failed start carries the driver's last lines.
fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(20)..].join("\n")
}
