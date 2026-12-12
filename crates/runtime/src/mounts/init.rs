use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    pub(crate) fn ensure_mount_init(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        if spec.mounts.is_empty() {
            return Ok(());
        }
        firemage_errors::ensure_valid!(
            spec.is_managed_oci() || spec.mount_init == Some(firemage_wire::MountInit::ManagedV1),
            "BYO mounts require mount_init=managed-v1 and the managed workload contract"
        );
        if spec.is_managed_oci() && self.directory(id).join("rootfs.ext4").try_exists()? {
            firemage_errors::ensure_state!(
                self.prepared_init_version(id, spec)
                    .is_some_and(|version| matches!(
                        version.as_slice(),
                        b"3\n" | b"4\n" | b"5\n" | b"6\n"
                    )),
                "this OCI disk predates mount readiness; rebuild its base before attaching mounts"
            );
        }
        Ok(())
    }
}

pub(crate) fn workload_script() -> String {
    r#"#!/bin/sh
set -eu
firemage_workload_cwd=$1
shift
firemage_workload_mode=one-shot
firemage_shutdown=0
firemage_stage=setup
if [ -f /firemage/input/firemage/workload.sh ]; then
    . /firemage/input/firemage/workload.sh
fi
finish() {
    status=$?
    trap - EXIT
    set +e
    mkdir -p /firemage/output
    printf '%s\n' "$status" > /firemage/output/exit-code
    printf '[firemage] %s exited with status %s\n' "$firemage_stage" "$status"
    sync
    if [ "$firemage_workload_mode" = keep-alive ] && [ "$firemage_shutdown" = 0 ]; then
        printf '[firemage] main program will not restart; guest remains running\n'
        while :; do sleep 3600 & wait "$!"; done
    fi
    exit "$status"
}
trap finish EXIT
trap 'firemage_shutdown=1; exit 143' TERM INT
if [ -f /firemage/input/user-data ]; then
    firemage_stage=userdata
    printf '[firemage] userdata started\n'
    /bin/sh /firemage/input/user-data <&0 &
    wait "$!"
    printf '[firemage] userdata completed\n'
    firemage_stage=setup
fi
cd "$firemage_workload_cwd"
firemage_stage=workload
printf '[firemage] main program started\n'
set +e
"$@" <&0 &
wait "$!"
exit $?
"#
    .into()
}
