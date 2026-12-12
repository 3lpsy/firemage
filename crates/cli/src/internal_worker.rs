use std::process::ExitCode;

/// Sandboxed helpers re-execute this binary with an internal flag as the first argument; their
/// stderr is relayed into the parent's log.
pub fn run() -> Option<ExitCode> {
    use firemage_logging::run_worker;
    Some(match std::env::args().nth(1)?.as_str() {
        "--internal-identity-tls-worker" => {
            run_worker("credential-tls", firemage_identity_tls::run_inherited)
        }
        "--internal-identity-ssh-worker" => {
            run_worker("credential-ssh", firemage_identity_ssh::run_inherited)
        }
        "--internal-identity-import-worker" => {
            run_worker("credential-import", firemage_identity_import::run_inherited)
        }
        "--internal-hardware-worker" => {
            run_worker("hardware", firemage_hardware_worker::run_inherited)
        }
        "--internal-usbfs-adapter" => {
            run_worker("usbfs", firemage_hardware_worker::run_inherited_usbfs)
        }
        "--internal-unix-connector" => {
            run_worker("unix-connector", firemage_unix_tunnel::run_inherited)
        }
        "--internal-mount-worker" => run_worker("mount", firemage_mount_worker::run_inherited),
        "--internal-svcmap-worker" => run_worker("service", firemage_svcmap_worker::run_inherited),
        _ => return None,
    })
}
