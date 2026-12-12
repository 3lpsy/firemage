#![allow(unsafe_code)]
use super::{state::Control, terminal::Terminal};
use firemage_guest_control_protocol::{Command, Config, Request};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read},
    os::fd::AsRawFd,
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::Duration,
};

const STATE: &str = "/run/firemage-control";
// Publish readiness after the requested boot features initialize; record optional capability failures.
pub fn serve(path: &Path) -> io::Result<()> {
    super::ensure_root()?;
    firemage_guest_workload::directory(STATE, true)?;
    for name in ["ready", "freezer"] {
        match fs::remove_file(format!("{STATE}/{name}")) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(firemage_guest_control_protocol::MAX_FRAME_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let config: Config = firemage_guest_control_protocol::decode(&bytes)?;
    config.ensure_valid()?;
    let listener = firemage_guest_session::listener::Listener::bind(
        firemage_guest_control_protocol::PORT,
        12,
    )?;
    crate::mounts::load_audit_interval(path);
    let mounts = crate::mounts::Registry::new()?;
    crate::mount_progress::serve(mounts.progress.clone())?;
    let mut missing = Vec::new();
    let freezer = match crate::mounts::initialize() {
        Ok(()) => true,
        Err(error) => {
            missing.push(
                format!("workload freezer unavailable: {error}")
                    .chars()
                    .take(512)
                    .collect(),
            );
            false
        }
    };
    if !config.mounts.is_empty() && !freezer {
        return Err(io::Error::other(
            "requested mounts require the workload freezer",
        ));
    }
    mounts.prepare_read_only(&config.mounts)?;
    let data_listener = firemage_guest_session::listener::Listener::bind(
        firemage_guest_control_protocol::MOUNT_PORT,
        128,
    );
    let mount_listener = match data_listener {
        Ok(listener) => {
            let registry = mounts.clone();
            std::thread::Builder::new()
                .name("mount-listener".into())
                .spawn(move || {
                    let _ = crate::mounts::serve_listener(listener, registry);
                })?;
            true
        }
        Err(error) => {
            missing.push(
                format!("mount listener unavailable: {error}")
                    .chars()
                    .take(512)
                    .collect(),
            );
            false
        }
    };
    if !config.mounts.is_empty() && !mount_listener {
        return Err(io::Error::other("requested mount listener is unavailable"));
    }
    mounts.replace(config.mounts.clone())?;
    let run = crate::mount_run::RunControl::open(
        firemage_guest_workload::directory("/run/firemage-mounts", true)?,
        fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .into(),
        mounts.progress.clone(),
    )?;
    mounts
        .run
        .set(run)
        .map_err(|_| io::Error::other("mount run service initialized twice"))?;
    crate::mounts::watch(mounts.clone());
    let mut terminal = Terminal::new();
    let mut terminal_config = config.terminal;
    if let Some(config) = terminal_config.as_mut() {
        config.mount_freezer = freezer;
    }
    terminal.apply(terminal_config)?;
    if !terminal.available {
        missing.push("terminal listener, PTY or pidfd unavailable".into());
    }
    let progress = mounts.progress.clone();
    let state = Arc::new(Mutex::new(Control {
        generation: config.generation,
        completed: VecDeque::new(),
        mounts,
        terminal,
        freezer,
        mount_listener,
        missing,
        usb: crate::usb::Registry::new(),
    }));
    if freezer {
        private_file("freezer", b"1")?;
    }
    private_file(
        "ready",
        fs::read("/proc/sys/kernel/random/boot_id")?.as_slice(),
    )?;
    let readers = AtomicUsize::new(0);
    let mutations = AtomicUsize::new(0);
    listener.serve("guest-control", None, move |socket, _permit| {
        let mut socket =
            crate::mount_progress::DeadlineSocket::from_file(socket, Duration::from_secs(2))?;
        let request: Request = firemage_guest_control_protocol::read_frame(&mut socket)?;
        request.ensure_valid()?;
        if matches!(
            request.command,
            Command::ShutdownCapabilities | Command::Shutdown
        ) {
            let _reader = super::progress::Slot::acquire(&readers, 8)?;
            return firemage_guest_control_protocol::write_frame(
                &mut socket,
                &super::shutdown::reply(&request),
            );
        }
        if matches!(
            request.command,
            Command::MountCapabilities | Command::MountStatus
        ) {
            let _reader = super::progress::Slot::acquire(&readers, 8)?;
            return firemage_guest_control_protocol::write_frame(
                &mut socket,
                &super::progress::reply(&request, &progress)?,
            );
        }
        let _mutation = super::progress::Slot::acquire(&mutations, 4)?;
        let mut socket = socket.into_file()?;
        deadline(&socket)?;
        let bytes = firemage_guest_control_protocol::encode(&request)?;
        let mut state = state
            .lock()
            .map_err(|_| io::Error::other("guest control lock failed"))?;
        let response = state.apply(request, bytes);
        firemage_guest_control_protocol::write_frame(&mut socket, &response)
    })
}

fn deadline(socket: &File) -> io::Result<()> {
    let timeout = libc::timeval {
        tv_sec: 10,
        tv_usec: 0,
    };
    for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn private_file(name: &str, bytes: &[u8]) -> io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(format!("{STATE}/{name}"))?;
    file.write_all(bytes)?;
    file.sync_all()
}
