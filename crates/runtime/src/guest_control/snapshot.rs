use super::boot::{Boot, read_boot_record};
use crate::Runtime;
use firemage_mount_types::MountRunPhase;
use firemage_wire::VmSpec;

fn ensure_snapshot_mounts(spec: &VmSpec, record: Option<&Boot>) -> anyhow::Result<()> {
    let control = record.is_some_and(|record| record.control);
    anyhow::ensure!(
        !control || spec.is_provisioned(),
        "snapshot has a running guest agent; enable guest_agent to restore it"
    );
    anyhow::ensure!(
        !spec.guest_agent || control,
        "snapshot has no guest agent; disable guest_agent or start a fresh VM"
    );
    if spec.mounts.is_empty() {
        return Ok(());
    }
    let record = record
        .ok_or_else(|| anyhow::anyhow!("mounted snapshot requires version 2 mount control"))?;
    record.ensure_valid()?;
    let run = record.mount_run.as_ref().ok_or_else(|| {
        anyhow::anyhow!("legacy mounted snapshots require a fresh compatible boot")
    })?;
    anyhow::ensure!(
        run.phase == MountRunPhase::Suspended && run.freeze_owner.is_some(),
        "mounted snapshot lacks owned suspension"
    );
    let status = record
        .status
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("mounted snapshot has no saved bindings"))?;
    anyhow::ensure!(
        status.mounts.len() == spec.mounts.len()
            && spec.mounts.iter().all(|attachment| status
                .mounts
                .iter()
                .any(|binding| attachment.is_data_binding_equal(&binding.config.attachment))),
        "mounted snapshot binding identity differs from its target"
    );
    Ok(())
}

impl Runtime {
    // Validate the saved contract before installing its files or launching a restored VMM.
    pub(crate) fn ensure_mount_snapshot_control(
        &self,
        spec: &VmSpec,
        value: Option<&serde_json::Value>,
    ) -> anyhow::Result<()> {
        let record: Option<Boot> = value
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()?;
        ensure_snapshot_mounts(spec, record.as_ref())
    }

    pub(crate) fn ensure_mount_snapshot_file(
        &self,
        spec: &VmSpec,
        path: &std::path::Path,
    ) -> anyhow::Result<()> {
        match read_boot_record(path) {
            Ok(record) => ensure_snapshot_mounts(spec, Some(&record)),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                ensure_snapshot_mounts(spec, None)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn mounted_legacy_and_unowned_snapshots_are_rejected_before_activation() {
        let mut spec: VmSpec = serde_json::from_value(json!({"name":"snapshot","rootfs":{"kind":"oci","image":"example/guest:1","size_mib":128}})).unwrap();
        let legacy: Boot = serde_json::from_value(
            json!({"version":1,"pid":null,"process_start":null,"vsock":true,"control":true}),
        )
        .unwrap();
        assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_err());
        spec.guest_agent = true;
        assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_ok());
        spec.mounts =
            serde_json::from_value(json!([{"mount_id":"project","guest_path":"/workspace"}]))
                .unwrap();
        assert!(ensure_snapshot_mounts(&spec, None).is_err());
        assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_err());
        let token = uuid::Uuid::new_v4().to_string();
        let mut value = json!({"version":2,"pid":null,"process_start":null,"vsock":true,"control":true,"status":{"generation":1,"mounts":[{"generation":1,"config":{"attachment":spec.mounts[0],"limits":firemage_mount_types::Limits::default(),"ignore":[]}}],"freezer":true,"terminal":false,"terminal_available":false,"missing":[]},"mount_run":{"run_token":token,"phase":"suspended","control_version":2,"boot_bindings":[],"freeze_owner":uuid::Uuid::new_v4().to_string()}});
        let record: Boot = serde_json::from_value(value.clone()).unwrap();
        ensure_snapshot_mounts(&spec, Some(&record)).unwrap();
        spec.mounts[0].startup = firemage_mount_types::MountStartup::Blocking;
        ensure_snapshot_mounts(&spec, Some(&record)).unwrap();
        spec.mounts[0].guest_path = "/different".into();
        assert!(ensure_snapshot_mounts(&spec, Some(&record)).is_err());
        value["mount_run"]["phase"] = json!("active");
        value["mount_run"]["freeze_owner"] = serde_json::Value::Null;
        assert!(
            ensure_snapshot_mounts(&spec, Some(&serde_json::from_value(value).unwrap())).is_err()
        );
    }
}
