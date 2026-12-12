use super::{PrepareInputs, ResolvedNetwork, firecracker_calls};
use crate::Runtime;
use firemage_wire::{IsolationMode, LaunchPlan, VmSpec};

impl Runtime {
    /// Resolves the launch command, API calls and seed manifest for any VM state.
    /// Reads definitions only: no jail, TAP, seed or identity files are created.
    pub async fn launch_plan(&self, owner: &str, id: &str) -> anyhow::Result<LaunchPlan> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        spec.validate()?;
        let restricted = self.is_restricted_network(owner, &spec).await?;
        let hardware = self
            .hardware()
            .hardware_environment(owner, id, &spec)
            .await?;
        let mut seed =
            crate::seed::manifest(&spec, restricted, hardware.values().any(Option::is_some));
        let sources = self.assets().asset_source_metadata(owner).await?;
        let advanced: std::collections::HashSet<_> = spec
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, attachment)| {
                attachment.install == firemage_wire::AssetInstallPolicy::Once
                    || sources
                        .get(&attachment.asset_id)
                        .is_some_and(|source| source.0 == firemage_wire::AssetSourceKind::Git)
            })
            .map(|(index, attachment)| {
                format!("firemage/attachments/{index}-{}", attachment.asset_id)
            })
            .collect();
        if !advanced.is_empty() {
            for entry in &mut seed {
                if advanced.contains(&entry.path) {
                    entry.destination = None;
                }
            }
            seed.push(firemage_wire::SeedEntry {
                path: "firemage/assets.json".into(),
                destination: None,
                mode: 0o600,
                source: "generated".into(),
            });
        }
        if seed.iter().any(|entry| entry.destination.is_some()) {
            seed.push(firemage_wire::SeedEntry {
                path: firemage_asset_install::FILE_MANIFEST_PATH.into(),
                destination: None,
                mode: 0o600,
                source: "generated".into(),
            });
        }
        let network = if let Some(net) = &spec.network {
            let definition = firemage_queries::network(&self.db, owner, &net.network).await?;
            let definition: firemage_wire::NetworkSpec = serde_json::from_str(&definition.spec)?;
            Some(ResolvedNetwork {
                attachment: net.clone(),
                mac: net.mac()?.to_owned(),
                gateway: definition.gateway,
                netmask: definition.subnet.map(|net| net.netmask()),
                // The TAP name is derived from the VM id; prepare creates the device itself.
                tap: firemage_network::identifiers(&row.id)?.0,
            })
        } else {
            None
        };
        // Jailed VMs see hard-linked copies under /resources; paths only, no linking here.
        // A Job attaches per-run clones, shown with a literal `runs/<run>/` placeholder.
        let run_dir = self.directory(&row.id).join("runs").join("<run>");
        let logs = if spec.kind().is_job() {
            run_dir.clone()
        } else {
            self.directory(&row.id)
        };
        let clone_location = |name: &str, clone: &str| {
            if spec.kind().is_job() && spec.security.mode != IsolationMode::Jailed {
                run_dir.join(clone)
            } else {
                self.resource_location(&row, &spec, name)
            }
        };
        let inputs = PrepareInputs {
            kernel: self.resource_location(&row, &spec, "kernel"),
            rootfs: clone_location("rootfs.ext4", "disk.ext4"),
            initrd: spec
                .initrd
                .as_ref()
                .map(|_| self.resource_location(&row, &spec, "initrd")),
            seed: (!seed.is_empty() || spec.is_userdata_configured())
                .then(|| self.resource_location(&row, &spec, "seed.ext4")),
            drives: spec
                .drives
                .iter()
                .map(|drive| {
                    let name = format!("drive-{}.img", drive.id);
                    let location = if drive.read_only {
                        self.resource_location(&row, &spec, &name)
                    } else {
                        clone_location(&name, &name)
                    };
                    (drive.id.clone(), location, drive.read_only)
                })
                .chain(spec.volumes.iter().map(|volume| {
                    let location = self.resource_location(&row, &spec, &volume.file_name());
                    (volume.drive_id(), location, false)
                }))
                .collect(),
            vsock: crate::guest_control::is_provisioned(&spec)
                .then(|| self.shell_device_path(&row, &spec)),
            network,
        };
        let command = if spec.socket.is_some() {
            Vec::new()
        } else if spec.security.mode == IsolationMode::Jailed {
            self.resolved_jailer_argv(&row, &spec).await?
        } else {
            self.firecracker_argv(&row, &logs)
        };
        Ok(LaunchPlan {
            command,
            calls: firecracker_calls(&spec, &inputs),
            seed,
        })
    }
}
