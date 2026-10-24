use anyhow::Context;

/// Contract version of the generated init, kept beside each built disk as `oci-init-version`.
pub const OCI_INIT_VERSION: &str = "6\n";

#[path = "oci_shutdown.rs"]
mod shutdown;

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
pub(crate) fn init(process: &serde_json::Value) -> anyhow::Result<String> {
    let args = process["args"]
        .as_array()
        .context("OCI image has no command")?;
    let mut init = format!("#!/bin/sh\nset -eu\n{}", shutdown::SCRIPT);
    init += r#"firemage_workload_mode=one-shot
firemage_stage=setup
finish() {
    status=$?
    trap - EXIT
    set +e
    mkdir -p /firemage/output
    printf '%s\n' "$status" > /firemage/output/exit-code
    firemage_finished=1
    printf '[firemage] %s exited with status %s\n' "$firemage_stage" "$status"
    sync
    if [ "$firemage_workload_mode" = keep-alive ]; then
        printf '[firemage] main program will not restart; guest remains running\n'
        while :; do firemage_run sleep 3600; done
    fi
    printf '[firemage] stopping guest\n'
    reboot -f
    while :; do sleep 3600; done
}
trap finish EXIT
if [ ! -r /proc/mounts ]; then
    mount -t proc proc /proc
fi
if [ "$$" -eq 1 ]; then
    printf '0\n' > /proc/sys/kernel/ctrl-alt-del
fi
ensure_mount() {
    while read -r device target rest; do
        if [ "$target" = "$2" ]; then return 0; fi
    done < /proc/mounts
    mount -t "$1" "$1" "$2"
}
ensure_mount sysfs /sys
ensure_mount devtmpfs /dev
mkdir -p /firemage/input /firemage/output
case " $(cat /proc/cmdline) " in
    *" firemage.seed=1 "*) mount -o ro /dev/vdb /firemage/input || exit 1;;
esac
"#;
    if let Some(env) = process["env"].as_array() {
        for value in env {
            let value = value.as_str().context("invalid OCI environment")?;
            let (key, _) = value.split_once('=').context("invalid OCI environment")?;
            anyhow::ensure!(
                !key.is_empty()
                    && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !key.as_bytes()[0].is_ascii_digit(),
                "invalid OCI environment key"
            );
            init += &format!("export {}\n", quote(value));
        }
    }
    init += "set --";
    for arg in args {
        init += &format!(" {}", quote(arg.as_str().context("invalid OCI argument")?));
    }
    init += "\nif [ -f /firemage/input/firemage/workload.sh ]; then\n    . /firemage/input/firemage/workload.sh\nfi\n";
    init += "if [ \"$#\" -eq 0 ] || [ -z \"$1\" ]; then\n    printf '[firemage] no workload command configured\\n' >&2\n    exit 127\nfi\n";
    init += "printf '[firemage] setup started\\n'\n";
    init += r#"if [ -f /firemage/input/firemage/network.sh ]; then
    firemage_run /bin/sh /firemage/input/firemage/network.sh
fi
if [ -f /firemage/input/firemage/environment.sh ]; then
    . /firemage/input/firemage/environment.sh
fi
if [ -f /firemage/input/firemage/setup.sh ]; then
    firemage_run /bin/sh /firemage/input/firemage/setup.sh
fi
"#;
    init += &format!(
        r#"if [ -f /firemage/input/firemage/control.json ]; then
    firemage_boot_id=$(cat /proc/sys/kernel/random/boot_id)
    firemage_control_wait=0
    while [ "$(cat /run/firemage-control/ready 2>/dev/null || true)" != "$firemage_boot_id" ] && [ "$firemage_control_wait" -lt 90 ]; do
        sleep 1
        firemage_control_wait=$((firemage_control_wait + 1))
    done
    if [ "$(cat /run/firemage-control/ready 2>/dev/null || true)" = "$firemage_boot_id" ]; then
        if [ -f /run/firemage-control/freezer ]; then
            exec /firemage/input/firemage/firemage-guest --workload /bin/sh /firemage/input/firemage/mount-workload.sh {} "$@"
        fi
    elif [ -f /firemage/input/firemage/control-required ]; then
        printf '[firemage] requested guest service failed to start\n' >&2
        exit 1
    else
        printf '[firemage] optional live guest updates unavailable\n' >&2
    fi
elif [ -f /firemage/input/firemage/mounts.json ]; then
    exec /firemage/input/firemage/firemage-guest --workload /bin/sh /firemage/input/firemage/mount-workload.sh {} "$@"
fi
"#,
        quote(process["cwd"].as_str().unwrap_or("/")),
        quote(process["cwd"].as_str().unwrap_or("/"))
    );
    init += r#"if [ -f /firemage/input/user-data ]; then
    firemage_stage=userdata
    printf '[firemage] userdata started\n'
    firemage_run /bin/sh /firemage/input/user-data
    printf '[firemage] userdata completed\n'
    firemage_stage=setup
fi
"#;
    init += &format!(
        "cd {} || exit 1\n",
        quote(process["cwd"].as_str().unwrap_or("/"))
    );
    init += "firemage_stage=workload\nprintf '[firemage] main program started\\n'\nset +e\nfiremage_run \"$@\"\nexit $?\n";
    Ok(init)
}

#[cfg(test)]
#[path = "tests/oci_init_tests.rs"]
mod tests;
