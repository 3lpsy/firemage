//! Where a journey finds the server, browser, driver and results directory: the variables
//! `just cargo-e2e` sets, else the ones forge-ci's browser gate supplies.
use anyhow::{Context, Result};
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// `FIREMAGE_E2E_BINARY`, else forge-ci's read-only HOST input copied once to an executable path.
pub(crate) fn server_binary() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("FIREMAGE_E2E_BINARY") {
        return Ok(PathBuf::from(path));
    }
    static STAGED: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    STAGED
        .get_or_init(|| stage_host_input().map_err(|error| format!("{error:#}")))
        .clone()
        .map_err(anyhow::Error::msg)
}

// The copy outlives every journey in the process; forge-ci removes the job state afterwards.
fn stage_host_input() -> Result<PathBuf> {
    let input = std::env::var_os("FORGE_CI_INPUT_HOST_PATH")
        .context("set FIREMAGE_E2E_BINARY or run through just cargo-e2e")?;
    let directory = tempfile::Builder::new()
        .prefix("fm-e2e-host-")
        .tempdir()?
        .keep();
    let binary = directory.join("firemage");
    std::fs::copy(&input, &binary).context("copy the HOST input")?;
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))?;
    Ok(binary)
}

/// `FIREMAGE_E2E_SCREENSHOT_DIR`, else a directory under the temporary directory.
pub(crate) fn screenshot_directory() -> PathBuf {
    std::env::var_os("FIREMAGE_E2E_SCREENSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("firemage-e2e/screenshots"))
}

/// The WebDriver server's name and program: geckodriver, or chromedriver at `CHROMEDRIVER` when
/// set, else on PATH.
pub(crate) fn driver_program(firefox: bool) -> (&'static str, OsString) {
    if firefox {
        return ("geckodriver", "geckodriver".into());
    }
    let program = std::env::var_os("CHROMEDRIVER").unwrap_or_else(|| "chromedriver".into());
    ("chromedriver", program)
}

/// `FIREMAGE_E2E_BROWSER_PATH`, then `CHROME_BIN`, then the usual Chromium installations.
pub(crate) fn browser_path() -> Option<String> {
    ["FIREMAGE_E2E_BROWSER_PATH", "CHROME_BIN"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain(
            [
                "/usr/bin/chromium-browser",
                "/usr/bin/chromium",
                "/usr/bin/google-chrome",
                "/opt/chrome-headless-shell/chrome-headless-shell",
            ]
            .map(str::to_owned),
        )
        .find(|path| Path::new(path).is_file())
}
