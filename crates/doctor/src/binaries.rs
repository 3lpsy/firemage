use crate::{Check, Status, preflight::TRUSTED_INSTALL};
use firemage_firecracker::{TESTED_MINOR, minor_release};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncReadExt;

const VERSION_FIX: &str =
    "install matching Firecracker and jailer releases of the tested minor version";

/// `serve` never checks its own binary, so an untrusted install path is only a warning.
pub(crate) fn firemage_binary() -> Check {
    let trusted = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|path| firemage_runtime_host_checks::ensure_trusted_path(&path));
    match trusted {
        Ok(path) => Check::ok("firemage-binary", path.display().to_string()),
        Err(error) => Check::warn("firemage-binary", error.to_string()).with_fix(TRUSTED_INSTALL),
    }
}

/// Replaces the ok `firecracker` and `jailer` rows with their version results. Binaries run
/// only after their trust check passed, and never under a custom VMM.
pub(crate) async fn probe_versions(
    checks: &mut [Check],
    firecracker: Option<&Path>,
    jailer: Option<&Path>,
) {
    let is_ok = |checks: &[Check], id| checks.iter().any(|c| c.id == id && c.status == Status::Ok);
    let Some(firecracker) = firecracker.filter(|_| is_ok(checks, "firecracker")) else {
        return;
    };
    let release = version(firecracker).await;
    let firecracker_row =
        firecracker_check(firecracker, release.as_deref().map_err(String::as_str));
    let jailer_row = match jailer.filter(|_| is_ok(checks, "jailer")) {
        Some(jailer) => {
            let own = version(jailer).await;
            let own = own.as_deref().map_err(String::as_str);
            Some(jailer_check(jailer, own, release.as_deref().ok()))
        }
        None => None,
    };
    for check in checks.iter_mut() {
        match check.id {
            "firecracker" => *check = firecracker_row.clone(),
            "jailer" => {
                if let Some(row) = &jailer_row {
                    *check = row.clone();
                }
            }
            _ => {}
        }
    }
}

/// Warns on any release but the tested minor; older releases lose guest vsock connections
/// after a pause and resume (CORE-045).
pub(crate) fn firecracker_check(path: &Path, version: Result<&str, &str>) -> Check {
    let path = path.display();
    let version = match version {
        Ok(version) => version,
        Err(error) => {
            return Check::warn(
                "firecracker",
                format!("{path}: cannot read its version: {error}"),
            )
            .with_fix(VERSION_FIX);
        }
    };
    let (major, minor) = TESTED_MINOR;
    let tested = format!("{major}.{minor}.x");
    let message = match minor_release(version) {
        Some(release) if release == TESTED_MINOR => {
            return Check::ok("firecracker", format!("{path} v{version}"));
        }
        Some(release) if release < TESTED_MINOR => format!(
            "{path} v{version} is older than the tested {tested}; guest shells and mounts lose their vsock connections after pause and resume"
        ),
        Some(_) => format!("{path} v{version} is newer than the tested {tested}"),
        None => format!("{path} reports version {version}; Firemage is tested with {tested}"),
    };
    Check::warn("firecracker", message).with_fix(VERSION_FIX)
}

/// The jailer must come from the same release as Firecracker.
pub(crate) fn jailer_check(
    path: &Path,
    version: Result<&str, &str>,
    firecracker: Option<&str>,
) -> Check {
    let path = path.display();
    match (version, firecracker) {
        (Err(error), _) => Check::warn(
            "jailer",
            format!("{path}: cannot read its version: {error}"),
        )
        .with_fix(VERSION_FIX),
        (Ok(version), Some(firecracker)) if version != firecracker => Check::warn(
            "jailer",
            format!("{path} v{version} differs from Firecracker v{firecracker}"),
        )
        .with_fix(VERSION_FIX),
        (Ok(version), _) => Check::ok("jailer", format!("{path} v{version}")),
    }
}

/// `PATH --version` with a cleared environment, no stdin, a 5 s deadline and 4 KiB of output.
async fn version(path: &Path) -> Result<String, String> {
    let mut child = tokio::process::Command::new(path)
        .arg("--version")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no output")?;
    // Dropping the future on timeout drops the child, which kills it.
    let run = async move {
        let mut output = Vec::new();
        (&mut stdout).take(4096).read_to_end(&mut output).await?;
        drop(stdout);
        Ok::<_, std::io::Error>((child.wait().await?, output))
    };
    let output = match tokio::time::timeout(Duration::from_secs(5), run).await {
        Ok(Ok((status, output))) if status.success() => output,
        Ok(Ok((status, _))) => return Err(format!("--version exited with {status}")),
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => return Err("--version did not finish within 5 s".into()),
    };
    parse_version(&String::from_utf8_lossy(&output))
        .ok_or_else(|| "unrecognized --version output".into())
}

/// The release in `Firecracker v1.17.0` or `Jailer v1.17.0`, without the `v`.
pub(crate) fn parse_version(output: &str) -> Option<String> {
    output.lines().next()?.split_whitespace().find_map(|word| {
        let version = word.strip_prefix('v').unwrap_or(word);
        (version.starts_with(|c: char| c.is_ascii_digit()) && version.contains('.'))
            .then(|| version.to_owned())
    })
}
