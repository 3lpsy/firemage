#[cfg(target_os = "linux")]
mod control;
#[cfg(target_os = "linux")]
mod listener;
#[cfg(target_os = "linux")]
mod main_session;
#[cfg(target_os = "linux")]
mod mount_progress;
#[cfg(target_os = "linux")]
mod mount_run;
#[cfg(target_os = "linux")]
mod mounts;
#[cfg(target_os = "linux")]
mod network;
#[cfg(target_os = "linux")]
mod session;
#[cfg(target_os = "linux")]
mod usb;
#[cfg(target_os = "linux")]
mod volumes;

fn main() {
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).as_deref() == Some("mounts") {
        std::process::exit(mount_progress::command(std::env::args().skip(2).collect()).into());
    }
    if let Err(error) = run() {
        eprintln!("firemage-guest: {error}");
        std::process::exit(1);
    }
}

fn run() -> std::io::Result<()> {
    let mut port = firemage_guest_protocol::PORT;
    let mut terminal_config = None;
    let mut args = std::env::args().skip(1).peekable();
    #[cfg(target_os = "linux")]
    if !matches!(
        args.peek().map(String::as_str),
        Some("--version" | "-V" | "--help" | "-h")
    ) {
        control::ensure_root()?;
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("firemage-guest {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "Usage: firemage-guest mounts status [PATH] [--json] | mounts wait [PATH] --timeout SECONDS | [--port PORT] [--terminal-config FILE] | --files CONFIG | --network-setup FILE | --volumes FILE | --install-files FILE | --install-assets FILE | --workload COMMAND ... | --mount-flush | --main -- COMMAND ...\nRead mount progress, run a managed guest service, or configure the guest."
                );
                return Ok(());
            }
            #[cfg(target_os = "linux")]
            "--workload" => return mounts::workload(args.collect()),
            #[cfg(target_os = "linux")]
            "--mount-flush" => return mounts::flush(),
            #[cfg(target_os = "linux")]
            "--main" => {
                if args.next().as_deref() != Some("--") {
                    return Err(std::io::Error::other(
                        "--main requires -- before the command",
                    ));
                }
                return main_session::main(args.collect());
            }
            #[cfg(target_os = "linux")]
            "--network-setup" => {
                let path = args.next().ok_or_else(|| {
                    std::io::Error::other("--network-setup requires a configuration path")
                })?;
                if args.next().is_some() {
                    return Err(std::io::Error::other("unexpected network setup argument"));
                }
                return network::run(std::path::Path::new(&path));
            }
            #[cfg(target_os = "linux")]
            "--volumes" => {
                let path = args.next().ok_or_else(|| {
                    std::io::Error::other("--volumes requires a configuration path")
                })?;
                if args.next().is_some() {
                    return Err(std::io::Error::other("unexpected volume argument"));
                }
                return volumes::run(std::path::Path::new(&path));
            }
            #[cfg(target_os = "linux")]
            "--install-assets" | "--install-files" => {
                let path = args.next().ok_or_else(|| {
                    std::io::Error::other(format!("{arg} requires a manifest path"))
                })?;
                if args.next().is_some() {
                    return Err(std::io::Error::other(
                        "unexpected asset installation argument",
                    ));
                }
                let path = std::path::Path::new(&path);
                let result = if arg == "--install-files" {
                    firemage_asset_install::run_file_manifest(path)
                } else {
                    firemage_asset_install::run_manifest(path)
                };
                return result.map_err(|error| std::io::Error::other(format!("{error:#}")));
            }
            #[cfg(target_os = "linux")]
            "--files" => {
                let path = args.next().ok_or_else(|| {
                    std::io::Error::other("--files requires a configuration path")
                })?;
                if args.next().is_some() {
                    return Err(std::io::Error::other("unexpected file service argument"));
                }
                return mounts::serve(std::path::Path::new(&path));
            }
            #[cfg(target_os = "linux")]
            "--control" => {
                let path = args.next().ok_or_else(|| {
                    std::io::Error::other("--control requires configuration path")
                })?;
                if args.next().is_some() {
                    return Err(std::io::Error::other("unexpected control argument"));
                }
                return control::serve(std::path::Path::new(&path));
            }
            "--port" => {
                port = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .filter(|value| *value > 0 && *value < u32::MAX)
                    .ok_or_else(|| std::io::Error::other("--port requires a valid vsock port"))?;
            }
            "--terminal-config" => {
                terminal_config = Some(args.next().ok_or_else(|| {
                    std::io::Error::other("--terminal-config requires a file path")
                })?);
            }
            _ => return Err(std::io::Error::other("unknown argument; use --help")),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let flag = terminal_config.as_deref().map(std::path::Path::new);
        let seeded = std::path::Path::new(session::SEEDED_CONFIG);
        let limits = session::Limits::resolve(flag, seeded)?;
        let registry = session::Registry::new(limits);
        // The shell service still runs when the main workload's socket cannot be set up.
        if let Some(main) = registry.limits.main {
            let registration = main_session::Registration {
                socket: firemage_guest_protocol::MAIN_SOCKET.into(),
                peer_uid: 0,
                console: main.serial.then(|| "/dev/console".into()),
            };
            if let Err(error) = main_session::listen(registry.clone(), registration) {
                eprintln!("firemage-guest: main workload terminal: {error}");
            }
        }
        listener::serve(port, registry)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (port, terminal_config);
        Err(std::io::Error::other("guest service requires Linux"))
    }
}

mod credentials;
