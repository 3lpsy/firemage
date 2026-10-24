use crate::{Check, preflight::probes::is_root};
use firemage_config::{HardwareHost, Server};
use firemage_unix_tunnel::{HostEndpoint, PeerSource};
use tokio_util::sync::CancellationToken;

const SOCKET_FIX: &str = "the socket must be owned by its daemon and its directories by root or that daemon, not group/world writable; set peer_uid to lock the owner";

/// hardware-identity, raw-usb, usbmuxd and bluetooth rows.
pub(crate) async fn checks(config: &Server) -> Vec<Check> {
    let Some(hardware) = &config.hardware else {
        return ["hardware-identity", "raw-usb", "usbmuxd", "bluetooth"]
            .map(|id| Check::skip(id, "no hardware configured"))
            .into();
    };
    let reserved = config.reserved_peers();
    vec![
        identity(hardware),
        raw_usb(hardware),
        socket(
            "usbmuxd",
            "usbmuxd",
            hardware.usbmuxd_endpoint(&reserved),
            hardware,
        )
        .await,
        socket(
            "bluetooth",
            "the D-Bus system bus",
            hardware.bluetooth_endpoint(&reserved),
            hardware,
        )
        .await,
    ]
}

/// Bluetooth's private bus needs real accounts; other methods only warn.
fn identity(hardware: &HardwareHost) -> Check {
    let read = |path| std::fs::read_to_string(path).unwrap_or_default();
    identity_row(hardware, &read("/etc/passwd"), &read("/etc/group"))
}

pub(crate) fn identity_row(hardware: &HardwareHost, passwd: &str, group: &str) -> Check {
    let mut missing = Vec::new();
    if !is_listed(passwd, hardware.uid) {
        missing.push(format!("uid {} has no /etc/passwd entry", hardware.uid));
    }
    if !is_listed(group, hardware.gid) {
        missing.push(format!("gid {} has no /etc/group entry", hardware.gid));
    }
    if missing.is_empty() {
        return Check::ok(
            "hardware-identity",
            format!("{}:{} are host accounts", hardware.uid, hardware.gid),
        );
    }
    let check = if hardware.bluetooth.is_some() {
        Check::fail("hardware-identity", missing.join("; "))
    } else {
        Check::warn("hardware-identity", missing.join("; "))
    };
    check.with_fix("create a dedicated system user and group for [server.hardware]")
}

/// Whether an account file lists `id` in its third field.
fn is_listed(text: &str, id: u32) -> bool {
    text.lines()
        .filter_map(|line| line.split(':').nth(2))
        .any(|value| value.parse::<u32>().is_ok_and(|value| value == id))
}

/// The same host checks the runtime makes before it offers raw USB.
fn raw_usb(hardware: &HardwareHost) -> Check {
    if !hardware.raw_usb.as_ref().is_some_and(|raw| raw.enabled) {
        return Check::skip("raw-usb", "raw USB is not enabled");
    }
    match firemage_hardware_usbip::UsbHost::open().and_then(|host| host.ensure_usbfs_available()) {
        Ok(()) => Check::ok("raw-usb", "/sys/bus/usb and /dev/bus/usb are ready"),
        Err(error) => Check::fail("raw-usb", format!("raw USB is unavailable: {error:#}"))
            .with_fix("run Firemage as root with sysfs and a root-owned /dev/bus/usb"),
    }
}

/// Checks the socket's metadata, then connects through the same helper Firemage uses (as
/// the hardware uid:gid without supplementary groups) and closes without sending bytes.
async fn socket(
    id: &'static str,
    daemon: &str,
    endpoint: Option<HostEndpoint>,
    hardware: &HardwareHost,
) -> Check {
    let Some(endpoint) = endpoint else {
        return Check::skip(id, "not configured");
    };
    let path = endpoint.path.display();
    let observation = firemage_unix_tunnel::observe_endpoint(&endpoint);
    match observation.status {
        "present" => {}
        "missing" => {
            return Check::warn(id, format!("{path} is missing; is {daemon} running?"))
                .with_fix(format!("start {daemon} or correct the socket path"));
        }
        _ => {
            let error = observation
                .error
                .unwrap_or_else(|| format!("{path} is unavailable"));
            return Check::fail(id, error).with_fix(SOCKET_FIX);
        }
    }
    let identity = format!("{}:{}", hardware.uid, hardware.gid);
    if !is_root() {
        return Check::skip(
            id,
            format!("{path} metadata is valid; run as root to connect as {identity}"),
        );
    }
    let peer = observation.peer.map_or_else(String::new, |peer| {
        let source = match peer.source {
            PeerSource::Configured => "configured",
            PeerSource::Discovered => "discovered",
        };
        format!(", peer uid {} ({source})", peer.uid)
    });
    match firemage_unix_tunnel::connect_endpoint(&endpoint, &CancellationToken::new()).await {
        Ok(stream) => {
            drop(stream);
            Check::ok(id, format!("connected to {path} as {identity}{peer}"))
        }
        Err(error) => {
            let detail = firemage_unix_tunnel::last_failure(&endpoint.path)
                .unwrap_or_else(|| format!("{path}: {error}"));
            Check::fail(id, detail).with_fix(SOCKET_FIX)
        }
    }
}
