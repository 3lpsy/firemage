use super::VmSpec;
use crate::{Asset, VmKind};

impl VmSpec {
    /// Structural checks for a stored or submitted spec; catalog references resolve in the runtime.
    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_name(&self.name)?;
        crate::validate_mount_attachments(&self.mounts)?;
        crate::validate_service_attachments(&self.services)?;
        anyhow::ensure!(
            self.services.is_empty() || (self.socket.is_none() && self.network.is_some()),
            "services require a managed VM with a network"
        );
        anyhow::ensure!(
            self.mounts.is_empty() || self.socket.is_none(),
            "mounts require a managed VM"
        );
        anyhow::ensure!(
            self.kind() == VmKind::Persistent || self.socket.is_none(),
            "Job VMs require a managed VM; attached sockets cannot be isolated per run"
        );
        self.ensure_keep_latest()?;
        for asset in self
            .kernel
            .iter()
            .chain(self.rootfs.iter())
            .chain(self.initrd.iter())
            .chain(self.drives.iter().map(|drive| &drive.asset))
        {
            asset.validate()?;
        }
        anyhow::ensure!(
            self.rootfs
                .iter()
                .chain(self.initrd.iter())
                .chain(self.drives.iter().map(|drive| &drive.asset))
                .all(|asset| !matches!(asset, Asset::Kernel { .. })),
            "catalog kernel references are only valid in the kernel field"
        );
        self.security.validate(self.vcpus)?;
        anyhow::ensure!(
            self.socket.is_some() == (self.security.mode == crate::IsolationMode::External),
            "attached sockets require explicit external isolation mode; external mode requires a socket"
        );
        anyhow::ensure!(
            !self.terminal || self.socket.is_none(),
            "terminal input requires a managed VM"
        );
        anyhow::ensure!(
            !self.guest_agent || self.socket.is_none(),
            "guest agent requires a managed VM"
        );
        if let Some(terminal) = &self.web_terminal {
            anyhow::ensure!(self.socket.is_none(), "web terminal requires a managed VM");
            terminal.validate()?;
        }
        crate::validate_environment(&self.environment)?;
        if let Some(workload) = &self.workload {
            workload.validate()?;
            anyhow::ensure!(
                self.socket.is_none() && matches!(self.rootfs, Some(Asset::Oci { .. })),
                "workload settings require a managed OCI rootfs; other images must run and stop their main program in their own guest init"
            );
        }
        crate::Workload::ensure_tty(self)?;
        if let Some(egress) = &self.egress {
            egress.validate()?;
            anyhow::ensure!(
                self.network.is_some() && self.socket.is_none(),
                "egress requires a managed VM and a Firemage-only network"
            );
        }
        self.egress_policies.ensure_valid(crate::ensure_asset_id)?;
        if let Some(socks) = &self.socks_listener {
            socks.validate()?;
            anyhow::ensure!(
                self.network.is_some() && self.socket.is_none(),
                "SOCKS requires a managed VM with a network interface"
            );
            anyhow::ensure!(
                socks.port != self.guest_proxy_port(),
                "SOCKS and HTTP listener ports must differ"
            );
            if let Some(egress) = &self.egress {
                anyhow::ensure!(
                    !egress.ports().contains(&socks.port),
                    "SOCKS listener port conflicts with an egress listener"
                );
            }
        }
        if !self.egress_policies.is_empty() {
            anyhow::ensure!(
                self.egress.is_none(),
                "choose a catalog policy or inline egress, not both"
            );
            anyhow::ensure!(
                self.network.is_some() && self.socket.is_none(),
                "egress requires a managed VM and a Firemage-only network"
            );
        }
        anyhow::ensure!(
            self.egress_http_port >= 1024,
            "egress HTTP port must be at least 1024"
        );
        anyhow::ensure!(
            self.monitoring.is_off() || (self.network.is_some() && self.socket.is_none()),
            "network monitoring requires a managed VM with a network interface"
        );
        anyhow::ensure!((1..=32).contains(&self.vcpus), "vcpus must be 1-32");
        anyhow::ensure!(
            (64..=1_048_576).contains(&self.memory_mib),
            "memory_mib must be 64-1048576"
        );
        anyhow::ensure!(
            !self.memory_management.reclaim || self.socket.is_none(),
            "memory reclaim requires a managed VM"
        );
        anyhow::ensure!(
            self.boot_args.len() <= 4096 && !self.boot_args.contains('\0'),
            "invalid boot arguments"
        );
        anyhow::ensure!(
            self.metadata.is_none() || self.network.is_some(),
            "MMDS requires a network interface; use an isolated network"
        );
        anyhow::ensure!(
            self.files.len() + self.attachments.len() + self.secret_attachments.len() <= 256,
            "at most 256 boot files are allowed"
        );
        self.ensure_userdata()?;
        let mut paths = std::collections::HashSet::new();
        for file in &self.files {
            anyhow::ensure!(
                paths.insert(&file.path)
                    && file.path != "user-data"
                    && file.path != "firemage"
                    && !file.path.starts_with("firemage/"),
                "duplicate or reserved boot file path"
            );
            file.validate()?;
        }
        let mut destinations = std::collections::HashSet::new();
        for destination in self
            .files
            .iter()
            .filter_map(|file| file.destination.as_deref())
        {
            anyhow::ensure!(
                destinations.insert(destination),
                "duplicate guest file destination"
            );
        }
        for attachment in &self.attachments {
            attachment.validate()?;
            anyhow::ensure!(
                destinations.insert(&attachment.destination),
                "duplicate guest file destination"
            );
        }
        for attachment in &self.secret_attachments {
            attachment.validate()?;
            anyhow::ensure!(
                destinations.insert(&attachment.destination),
                "duplicate guest file destination"
            );
        }
        for a in &destinations {
            for b in &destinations {
                anyhow::ensure!(
                    a == b || !b.starts_with(&format!("{a}/")),
                    "guest file destinations cannot overlap"
                );
            }
        }
        let mut ids = std::collections::HashSet::from(["rootfs", "seed"]);
        for drive in &self.drives {
            crate::ensure_name(&drive.id)?;
            anyhow::ensure!(ids.insert(&drive.id), "duplicate or reserved drive id");
        }
        self.validate_volume_placement()?;
        if let Some(net) = &self.network {
            net.ensure_input_valid()?;
        }
        Ok(())
    }

    /// Firecracker drive ids allow only letters, digits and underscores. Define and edit check
    /// ids new to `previous`, so stored specs keep loading.
    pub fn ensure_drive_ids(&self, previous: Option<&VmSpec>) -> anyhow::Result<()> {
        for drive in &self.drives {
            let is_stored =
                previous.is_some_and(|spec| spec.drives.iter().any(|old| old.id == drive.id));
            anyhow::ensure!(
                is_stored
                    || drive
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "drive id {} may contain only letters, digits and underscores",
                drive.id
            );
        }
        Ok(())
    }
    /// Native MMDS needs IPv4; only meaningful once the server has assigned the attachment.
    pub fn ensure_resolved_mmds(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.metadata.is_none() || self.network.as_ref().is_some_and(|n| n.address.is_some()),
            "Native MMDS requires IPv4; use a dual-stack network for metadata."
        );
        Ok(())
    }
}
