use crate::Runtime;
use firemage_wire::{VmSpec, VmUpdateCapability, VmUpdateMode, VmUpdateStatus};

const LIVE: &[&str] = &[
    "name",
    "description",
    "keep_latest",
    "monitoring",
    "mounts",
    "mounts.startup",
    "rootfs.registry.auth",
    "services",
    "egress",
    "egress_policies",
    "socks_listener",
    "security.cpu_percent",
    "web_terminal",
    "web_terminal.command",
    "web_terminal.user",
    "web_terminal.sessions",
];
const RESTART: &[&str] = &[
    "egress_http_port",
    "environment",
    "userdata",
    "userdata_asset",
    "files",
    "attachments",
    "secret_attachments",
    "metadata",
    "workload",
    "kernel",
    "initrd",
    "rootfs",
    "vcpus",
    "memory_mib",
    "memory_management",
    "boot_args",
    "network",
    "terminal",
    "drives",
    "volumes",
    "mount_init",
    "guest_agent",
    "web_terminal.max_sessions",
    "web_terminal.scrollback_kib",
    "web_terminal.detached_timeout_secs",
    "security.memory_overhead_mib",
    "security.pids_max",
    "security.file_size_mib",
    "security.open_files",
];

impl Runtime {
    pub async fn update_status(&self, owner: &str, id: &str) -> anyhow::Result<VmUpdateStatus> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let stopped = matches!(row.state.as_str(), "defined" | "stopped" | "failed");
        let shutting_down = self.shutdown_operation(&row)?.is_some();
        let stable = !shutting_down
            && (stopped || matches!(row.state.as_str(), "running" | "paused" | "ready"));
        let control =
            if !shutting_down && row.state == "running" && self.is_managed_control_boot(&row) {
                self.guest_control_status(&row, &spec).await.ok()
            } else {
                None
            };
        let mut fields = Vec::new();
        for field in LIVE
            .iter()
            .filter(|f| **f != "keep_latest" || spec.kind().is_job())
            .filter(|f| {
                **f != "rootfs.registry.auth" || (spec.is_managed_oci() && !spec.kind().is_job())
            })
        {
            let reason = if shutting_down {
                Some("VM is shutting down; wait for it to exit".into())
            } else if !stable {
                Some("Wait until the VM state settles".into())
            } else if stopped
                || matches!(
                    *field,
                    "name"
                        | "description"
                        | "keep_latest"
                        | "mounts.startup"
                        | "rootfs.registry.auth"
                        | "web_terminal.command"
                        | "web_terminal.user"
                        | "web_terminal.sessions"
                )
            {
                None
            } else if matches!(*field, "mounts" | "web_terminal") {
                if row.state == "paused" {
                    Some("Resume the VM to apply this change".into())
                } else if row.state == "ready" {
                    Some("Start the VM before updating its guest services".into())
                } else if !self.is_managed_control_boot(&row) {
                    Some("Enable the guest agent and restart the VM; custom disks need a compatible helper and init".into())
                } else if control.as_ref().is_none_or(|status| {
                    if *field == "mounts" {
                        !status.freezer
                    } else {
                        !status.terminal_available
                    }
                }) {
                    Some(
                        control
                            .as_ref()
                            .map(|s| s.missing.join("; "))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "Guest update service is unavailable".into()),
                    )
                } else {
                    None
                }
            } else if *field == "security.cpu_percent"
                && spec.security.mode != firemage_wire::IsolationMode::Jailed
            {
                Some("Live CPU limits require a managed jailer cgroup".into())
            } else if *field != "security.cpu_percent" && spec.socket.is_some() {
                Some("Requires a host-managed network interface".into())
            } else if *field != "security.cpu_percent" && spec.network.is_none() {
                Some("Requires restart to add a network interface".into())
            } else {
                None
            };
            let reason = if *field == "security.cpu_percent" && !stopped && reason.is_none() {
                self.ensure_live_cpu(&row, &spec)
                    .await
                    .err()
                    .map(|error| error.to_string())
            } else {
                reason
            };
            fields.push(VmUpdateCapability {
                field: (*field).into(),
                mode: if reason.is_some() {
                    VmUpdateMode::Unavailable
                } else {
                    VmUpdateMode::Live
                },
                reason,
            });
        }
        fields.extend(RESTART.iter().map(|field| VmUpdateCapability {
            field: (*field).into(),
            mode: if shutting_down {
                VmUpdateMode::Unavailable
            } else {
                VmUpdateMode::Restart
            },
            reason: Some(if shutting_down {
                "VM is shutting down; wait for it to exit".into()
            } else if *field == "egress_http_port" {
                "Proxy environment is set at boot".into()
            } else {
                "Requires restart".into()
            }),
        }));
        let mut operation =
            self.update_journal(id)?
                .map(|journal| firemage_wire::VmPendingUpdate {
                    id: journal.id,
                    fields: journal.fields,
                    error: journal.error,
                });
        if operation.is_none() {
            operation = self
                .catalog_updates()?
                .into_iter()
                .find(|update| update.vms.iter().any(|vm| vm.id == id))
                .map(|update| firemage_wire::VmPendingUpdate {
                    id: update.operation,
                    fields: vec![update.kind],
                    error: update.error,
                });
        }
        Ok(VmUpdateStatus {
            legacy_shell: spec.web_terminal.is_some()
                && !stopped
                && !self.is_managed_control_boot(&row),
            spec_revision: firemage_wire::vm_spec_revision(&spec)?,
            fields,
            operation,
        })
    }
}
