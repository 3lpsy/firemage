use super::parse::{PasswdUser, parse_libtest_summary, select_non_root_user};
use anyhow::{Context, bail};
use firemage_test_host::{host::Host, lane::Outcome, process};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// Every staged test binary that `kernel-tests` expects under `bundle_root`.
pub const KERNEL_TEST_BINS: &[&str] = &[
    "tests/firemage-test-support",
    "tests/network-lib",
    "tests/network-live",
    "tests/netmon-it",
    "tests/unix-tunnel-lib",
    "tests/unix-tunnel-connector",
    "tests/egress-proxy-unix-tunnels",
    "tests/server-lib",
    "tests/identity-ssh-worker-fixture",
];

#[derive(Clone, Copy)]
enum Mode {
    Root,
    IsolatedNetns,
    ProtectedTmpdir,
    NonRootUser,
}

#[derive(Clone, Copy)]
enum Filter {
    AllIgnored,
    Prefix(&'static str),
    ExactIgnored(&'static str),
    Exact(&'static str),
}

// (bundle-relative binary, filter, expected passed count, execution mode)
const SUITES: &[(&str, Filter, usize, Mode)] = &[
    ("tests/network-lib", Filter::AllIgnored, 10, Mode::Root),
    (
        "tests/network-live",
        Filter::ExactIgnored("live_update_fences_foreign_route_failure_and_repairs_before_opening"),
        1,
        Mode::Root,
    ),
    (
        "tests/netmon-it",
        Filter::ExactIgnored("live::veth_traffic_becomes_flow_rows"),
        1,
        Mode::IsolatedNetns,
    ),
    ("tests/unix-tunnel-lib", Filter::AllIgnored, 2, Mode::Root),
    (
        "tests/unix-tunnel-connector",
        Filter::ExactIgnored("connector_identity_restart_rejection_and_cancellation"),
        1,
        Mode::Root,
    ),
    (
        "tests/unix-tunnel-connector",
        Filter::Exact("connector_from_root_private_executable_directory"),
        1,
        Mode::Root,
    ),
    (
        "tests/egress-proxy-unix-tunnels",
        Filter::ExactIgnored("unix_streams_revoke_and_account_without_host_paths"),
        1,
        Mode::Root,
    ),
    (
        "tests/server-lib",
        Filter::Prefix("update_install::execute::tests::"),
        2,
        Mode::ProtectedTmpdir,
    ),
    (
        "tests/identity-ssh-worker-fixture",
        Filter::ExactIgnored("confined_ssh_git_protocols"),
        1,
        Mode::NonRootUser,
    ),
];

pub fn run(host: &Host, bundle_root: &Path) -> Outcome {
    let work = host.root.join("kernel-tests");
    let result = execute(&work, bundle_root);
    if let Err(error) = &result {
        eprintln!("kernel-tests failed: {error:#}");
    }
    let is_cleaned = !work.exists() || fs::remove_dir_all(&work).is_ok();
    if !is_cleaned {
        eprintln!("kernel-tests cleanup failed: {} remains", work.display());
    }
    Outcome {
        is_passed: result.is_ok(),
        is_cleaned,
    }
}

fn mkdir(path: &Path, mode: u32) -> anyhow::Result<()> {
    fs::create_dir(path).with_context(|| format!("create {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn execute(work: &Path, bundle_root: &Path) -> anyhow::Result<()> {
    let (bin_dir, protected_tmp) = (work.join("bin"), work.join("protected-tmp"));
    for (dir, mode) in [(work, 0o755), (&bin_dir, 0o755), (&protected_tmp, 0o700)] {
        mkdir(dir, mode)?;
    }
    // `firemage_test_support::fixtures::binary()` looks at `current_exe()/../../firemage-test-support`.
    stage_binary(bundle_root, work, "tests/firemage-test-support")?;
    let passwd = fs::read_to_string("/etc/passwd").context("read /etc/passwd")?;
    let user = select_non_root_user(&passwd, std::env::var("SUDO_USER").ok().as_deref())
        .context("no non-root passwd account with a login shell found")?;
    let mut total = 0usize;
    for &(rel, filter, expected, mode) in SUITES {
        let bin = stage_binary(bundle_root, &bin_dir, rel)?;
        let mut cmd = build_command(mode, work, &protected_tmp, &bin, &user, filter)?;
        let out = process::output(&mut cmd, TEST_TIMEOUT).with_context(|| format!("run {rel}"))?;
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        if !out.status.success() {
            bail!("`{rel}` failed ({}):\n{stdout}\n{stderr}", out.status);
        }
        let summary = parse_libtest_summary(&stdout)
            .with_context(|| format!("{rel}: missing summary\n{}", process::tail(&out.stdout)))?;
        if summary.passed != expected || summary.failed != 0 || summary.ignored != 0 {
            bail!("{rel}: expected {expected} passed, got {summary:?}\n{stdout}\n{stderr}");
        }
        total += summary.passed;
        eprintln!("kernel-tests: {rel} ({} passed)", summary.passed);
    }
    anyhow::ensure!(total == 20, "expected 20 kernel tests, ran {total}");
    Ok(())
}

// Copy into root-owned 0755 work/bin so nested --user namespaces and setpriv can exec current_exe().
fn stage_binary(bundle_root: &Path, bin_dir: &Path, rel: &str) -> anyhow::Result<PathBuf> {
    let src = bundle_root.join(rel);
    anyhow::ensure!(src.is_file(), "missing test binary {}", src.display());
    let dst = bin_dir.join(src.file_name().context("test binary file name")?);
    if !dst.is_file() {
        fs::copy(&src, &dst)
            .with_context(|| format!("stage {} -> {}", src.display(), dst.display()))?;
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o755))?;
    }
    Ok(dst)
}

fn prepare_non_root(work: &Path, binary: &Path, user: &PasswdUser) -> anyhow::Result<Command> {
    let (home, tmp) = (work.join("user-home"), work.join("user-tmp"));
    for dir in [&home, &tmp] {
        mkdir(dir, 0o700)?;
        std::os::unix::fs::chown(dir, Some(user.uid), Some(user.gid))?;
    }
    let mut c = Command::new("/usr/bin/setpriv");
    c.env_clear()
        .envs([
            ("USER", user.name.as_str()),
            ("LOGNAME", user.name.as_str()),
        ])
        .envs([("HOME", home.as_os_str()), ("TMPDIR", tmp.as_os_str())])
        .args([
            format!("--reuid={}", user.uid),
            format!("--regid={}", user.gid),
            "--clear-groups".into(),
            "--".into(),
        ])
        .arg(binary);
    Ok(c)
}

fn build_command(
    mode: Mode,
    work: &Path,
    protected_tmp: &Path,
    binary: &Path,
    user: &PasswdUser,
    filter: Filter,
) -> anyhow::Result<Command> {
    let mut cmd = match mode {
        Mode::Root | Mode::ProtectedTmpdir => Command::new(binary),
        Mode::IsolatedNetns => {
            let mut c = Command::new("/usr/bin/unshare");
            c.args(["--net", "--"]).arg(binary);
            c
        }
        Mode::NonRootUser => prepare_non_root(work, binary, user)?,
    };
    cmd.env("PATH", DEFAULT_PATH);
    match filter {
        Filter::AllIgnored => cmd.args(["--ignored", "--test-threads=1"]),
        Filter::Prefix(p) => cmd.args(["--ignored", "--test-threads=1", p]),
        Filter::ExactIgnored(n) => cmd.args(["--ignored", "--exact", n]),
        Filter::Exact(n) => cmd.args(["--exact", n]),
    };
    if matches!(mode, Mode::ProtectedTmpdir) {
        cmd.env("TMPDIR", protected_tmp);
    }
    Ok(cmd)
}
