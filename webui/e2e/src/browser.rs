use crate::process::{Processes, browser_path, free_port, guarded, logged, ready};
use anyhow::{Context, Result};
use std::path::Path;
use thirtyfour::prelude::*;

pub(crate) async fn start(
    client: &reqwest::Client,
    processes: &mut Processes,
    results: &Path,
    name: &str,
    with_oidc: bool,
) -> Result<WebDriver> {
    let browser = std::env::var("FIREMAGE_E2E_BROWSER").unwrap_or_else(|_| "chromium".into());
    anyhow::ensure!(
        matches!(browser.as_str(), "chromium" | "firefox"),
        "FIREMAGE_E2E_BROWSER must be chromium or firefox"
    );
    let firefox = browser == "firefox";
    let program = if firefox {
        "geckodriver"
    } else {
        "chromedriver"
    };
    let port = free_port()?;
    let driver_url = format!("http://127.0.0.1:{port}");
    let mut command = guarded(program);
    if firefox {
        command.args(["--port", &port.to_string()]);
    } else {
        command.arg(format!("--port={port}"));
        command.arg("--allowed-ips=127.0.0.1");
    }
    processes.0.push(logged(
        &mut command,
        results.join(format!("{name}-{program}.log")),
    )?);
    ready(
        client,
        &format!("{driver_url}/status"),
        processes.0.last_mut().expect("driver process"),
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
        caps.accept_insecure_certs(with_oidc)?;
        if let Some(path) = browser_path() {
            caps.set_binary(&path)?;
        }
        caps.into()
    };
    WebDriver::new(&driver_url, caps)
        .await
        .with_context(|| format!("start desktop {browser} session"))
}
