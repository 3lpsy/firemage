#![allow(unsafe_code)]
use crate::Check;
use firemage_config::Server;
use std::path::Path;

/// Service-map, hardware and mount workers start exactly these two, not a PATH lookup.
const WORKER_TOOLS: [&str; 2] = ["/usr/bin/bwrap", "/usr/bin/ldd"];
const DBUS_DAEMON: &str = "/usr/bin/dbus-daemon";

/// worker-sandbox and dbus-daemon rows.
pub(crate) fn checks(config: &Server) -> Vec<Check> {
    let mounts = config.mount_policy();
    let is_needed = config.service_map_policy().enabled
        || config.hardware.is_some()
        || config.credential_workers.is_some()
        || !mounts.roots.is_empty()
        || !mounts.object_storage.is_empty();
    let has_bluetooth = config
        .hardware
        .as_ref()
        .is_some_and(|hardware| hardware.bluetooth.is_some());
    vec![
        worker_sandbox(is_needed, |path| Path::new(path).is_file()),
        dbus_daemon(has_bluetooth, Path::new(DBUS_DAEMON).is_file()),
        credentials(config),
    ]
}

pub(crate) fn worker_sandbox(is_needed: bool, exists: impl Fn(&str) -> bool) -> Check {
    if !is_needed {
        return Check::skip(
            "worker-sandbox",
            "no service maps, hardware or mounts configured",
        );
    }
    let missing: Vec<_> = WORKER_TOOLS
        .into_iter()
        .filter(|path| !exists(path))
        .collect();
    if missing.is_empty() {
        return Check::ok(
            "worker-sandbox",
            "/usr/bin/bwrap and /usr/bin/ldd are present",
        );
    }
    Check::fail(
        "worker-sandbox",
        format!(
            "{} {} missing; service-map, hardware and mount workers run in a bubblewrap sandbox",
            missing.join(" and "),
            if missing.len() == 1 { "is" } else { "are" }
        ),
    )
    .with_fix("install bubblewrap and glibc's ldd at /usr/bin")
}

pub(crate) fn dbus_daemon(has_bluetooth: bool, exists: bool) -> Check {
    match (has_bluetooth, exists) {
        (false, _) => Check::skip("dbus-daemon", "Bluetooth is not configured"),
        (true, true) => Check::ok("dbus-daemon", format!("{DBUS_DAEMON} is present")),
        (true, false) => Check::fail(
            "dbus-daemon",
            format!("{DBUS_DAEMON} is missing; Bluetooth forwarding runs a private bus with it"),
        )
        .with_fix("install the dbus-daemon package"),
    }
}

fn credentials(config: &Server) -> Check {
    use std::os::unix::fs::MetadataExt;
    let valid = std::fs::metadata("/usr/bin/ssh-agent")
        .is_ok_and(|meta| meta.is_file() && meta.uid() == 0 && meta.mode() & 0o022 == 0);
    if !valid {
        return Check::warn(
            "credential-workers",
            "managed SSH credentials require a root-owned /usr/bin/ssh-agent",
        )
        .with_fix(
            "install openssh-clients and configure a dedicated non-root credential_workers uid/gid",
        );
    }
    if config.credential_workers.is_none() && unsafe { libc::geteuid() } == 0 {
        return Check::warn(
            "credential-workers",
            "root service has no credential worker identity configured",
        )
        .with_fix(
            "set credential_workers.uid and credential_workers.gid to a dedicated non-root account",
        );
    }
    Check::ok(
        "credential-workers",
        "OpenSSH agent is installed; managed keys run in isolated workers",
    )
}
