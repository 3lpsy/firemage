use anyhow::Context;
use clap::{Args, ValueEnum};
use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    process::Command,
};

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum Suite {
    #[default]
    Verify,
    Cli,
    Firecracker,
    Vm,
    Socks,
    Direct,
    RawUsb,
    MountBench,
}

#[derive(Args, Debug)]
pub struct Options {
    /// Production executable to exercise, built from the same source as this runner.
    #[arg(long)]
    pub binary: PathBuf,
    #[arg(long, value_enum, default_value_t = Suite::Verify)]
    pub suite: Suite,
    /// Explicitly authorize tests that create VMs and change host networking.
    #[arg(long)]
    pub confirm: bool,
    #[arg(
        long,
        env = "FIREMAGE_CI_RESULTS_DIR",
        default_value = "target/infra-results"
    )]
    pub results_dir: PathBuf,
    #[arg(
        long,
        env = "FIREMAGE_TEST_FIXTURES",
        default_value = "/opt/firemage/fixtures"
    )]
    pub fixtures_dir: PathBuf,
    /// Exact candidate kernel used by required raw USB and VM memory-reclaim acceptance.
    #[arg(long, env = "FIREMAGE_HARDWARE_KERNEL")]
    pub hardware_kernel: Option<PathBuf>,
    /// Verified benchmark bundle used by the narrow mount benchmark suite.
    #[arg(long)]
    pub benchmark_bundle: Option<PathBuf>,
}

fn ensure_confirmed(confirm: bool) -> anyhow::Result<()> {
    if confirm {
        return Ok(());
    }
    anyhow::ensure!(
        std::io::stdin().is_terminal(),
        "infrastructure tests require --confirm without a terminal"
    );
    eprint!(
        "Run infrastructure tests on this host? Tests may start VMs and create TAP/firewall rules. Type 'yes': "
    );
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    anyhow::ensure!(answer.trim() == "yes", "infrastructure tests cancelled");
    Ok(())
}

pub fn run(options: Options) -> anyhow::Result<()> {
    ensure_confirmed(options.confirm)?;
    anyhow::ensure!(
        options.fixtures_dir.is_absolute(),
        "fixture directory must be absolute"
    );
    let binary = std::fs::canonicalize(&options.binary).context("cannot locate --binary")?;
    let guest_helper = std::env::var_os("FIREMAGE_GUEST_BIN_PATH")
        .map(|path| std::fs::canonicalize(path).context("cannot locate FIREMAGE_GUEST_BIN_PATH"))
        .transpose()?;
    let benchmark_bundle = options
        .benchmark_bundle
        .as_ref()
        .map(|path| std::fs::canonicalize(path).context("cannot locate --benchmark-bundle"))
        .transpose()?;
    anyhow::ensure!(
        !matches!(options.suite, Suite::MountBench) || benchmark_bundle.is_some(),
        "--suite mount-bench requires --benchmark-bundle"
    );
    let hardware_kernel = options
        .hardware_kernel
        .as_ref()
        .map(|path| std::fs::canonicalize(path).context("cannot locate --hardware-kernel"))
        .transpose()?;
    if let Some(kernel) = &hardware_kernel {
        anyhow::ensure!(kernel.is_file(), "--hardware-kernel must be a regular file");
    }
    anyhow::ensure!(
        binary.is_file(),
        "--binary must be a regular executable file"
    );
    let version = Command::new(&binary)
        .arg("--version")
        .output()
        .context("cannot execute --binary")?;
    anyhow::ensure!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout).trim()
                == concat!("firemage ", env!("CARGO_PKG_VERSION")),
        "--binary must be firemage matching the runner version"
    );
    std::fs::create_dir_all(&options.results_dir)?;
    let results = std::fs::canonicalize(&options.results_dir)?;
    let temporary = tempfile::Builder::new()
        .prefix("fm-infra-")
        .tempdir_in("/tmp")?;
    crate::assets::unpack(temporary.path())?;
    let cases: &[(&str, bool)] = match options.suite {
        Suite::Verify => &[
            ("test-cli.py", false),
            ("test-mount-remote.py", false),
            ("test-firecracker.py", true),
            ("test-vm.py", true),
            ("test-socks.py", true),
            ("test-direct.py", true),
        ],
        Suite::Cli => &[("test-cli.py", false), ("test-mount-remote.py", false)],
        Suite::Firecracker => &[("test-firecracker.py", true)],
        Suite::Vm => &[("test-vm.py", true)],
        Suite::Socks => &[("test-socks.py", true)],
        Suite::Direct => &[("test-direct.py", true)],
        Suite::RawUsb => &[("test-raw-usb.py", true)],
        Suite::MountBench => &[("bench/guest.py", true)],
    };
    let mut report = crate::report::Report::new(&results)?;
    for (script, privileged) in cases {
        eprintln!("Running {script}");
        let mut command = if *privileged {
            let mut command = Command::new("sudo");
            command.args(["-n", "env"]);
            for (key, value) in [
                ("FIREMAGE_TEST_BINARY", binary.as_path()),
                ("FIREMAGE_CI_RESULTS_DIR", results.as_path()),
                ("FIREMAGE_TEST_FIXTURES", options.fixtures_dir.as_path()),
            ] {
                let mut variable = std::ffi::OsString::from(key);
                variable.push("=");
                variable.push(value);
                command.arg(variable);
            }
            if let Some(kernel) = &hardware_kernel {
                let mut variable = std::ffi::OsString::from("FIREMAGE_HARDWARE_KERNEL=");
                variable.push(kernel);
                command.arg(variable);
            }
            if let Some(helper) = &guest_helper {
                let mut variable = std::ffi::OsString::from("FIREMAGE_GUEST_BIN_PATH=");
                variable.push(helper);
                command.arg(variable);
            }
            if let Some(bundle) = &benchmark_bundle {
                let mut variable = std::ffi::OsString::from("FIREMAGE_BENCH_BUNDLE=");
                variable.push(bundle);
                command.arg(variable);
            }
            command.arg("python3");
            command
        } else {
            Command::new("python3")
        };
        command
            .arg("-u")
            .arg(
                temporary
                    .path()
                    .join("crates/tests-infra/scripts")
                    .join(script),
            )
            .current_dir(temporary.path())
            .env("FIREMAGE_TEST_BINARY", &binary)
            .env("FIREMAGE_CI_RESULTS_DIR", &results)
            .env("FIREMAGE_TEST_FIXTURES", &options.fixtures_dir);
        if let Some(kernel) = &hardware_kernel {
            command.env("FIREMAGE_HARDWARE_KERNEL", kernel);
        } else {
            command.env_remove("FIREMAGE_HARDWARE_KERNEL");
        }
        if let Some(helper) = &guest_helper {
            command.env("FIREMAGE_GUEST_BIN_PATH", helper);
        }
        if let Some(bundle) = &benchmark_bundle {
            command.env("FIREMAGE_BENCH_BUNDLE", bundle);
        } else {
            command.env_remove("FIREMAGE_BENCH_BUNDLE");
        }
        let name = if *script == "bench/guest.py" {
            "mount-bench"
        } else {
            script
                .strip_prefix("test-")
                .and_then(|name| name.strip_suffix(".py"))
                .expect("suite script name")
        };
        report.run(name, &mut command)?;
    }
    report.finish()?;
    eprintln!(
        "Infrastructure tests passed; results: {}",
        results.display()
    );
    Ok(())
}
