#!/bin/sh
set -eu
finish() {
    status=$?
    trap - EXIT
    set +e
    mkdir -p /firemage/output
    printf '%s\n' "$status" > /firemage/output/exit-code
    sync
    reboot -f
    while :; do sleep 3600; done
}
trap finish EXIT
if [ ! -r /proc/mounts ]; then
    mount -t proc proc /proc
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
mount -o ro /dev/vdb /firemage/input
if [ -f /firemage/input/firemage/network.sh ]; then
    /bin/sh /firemage/input/firemage/network.sh
fi
if [ -f /firemage/input/firemage/environment.sh ]; then
    . /firemage/input/firemage/environment.sh
fi
if [ -f /firemage/input/firemage/setup.sh ]; then
    /bin/sh /firemage/input/firemage/setup.sh
fi
if [ -f /firemage/input/firemage/control.json ]; then
    firemage_boot_id=$(cat /proc/sys/kernel/random/boot_id)
    firemage_control_wait=0
    while [ "$(cat /run/firemage-control/ready 2>/dev/null || true)" != "$firemage_boot_id" ] && [ "$firemage_control_wait" -lt 90 ]; do
        sleep 1
        firemage_control_wait=$((firemage_control_wait + 1))
    done
    if [ "$(cat /run/firemage-control/ready 2>/dev/null || true)" = "$firemage_boot_id" ]; then
        if [ -f /run/firemage-control/freezer ]; then
            exec /usr/local/bin/firemage-guest --workload /bin/sh /firemage/input/firemage/mount-workload.sh / /bin/sh /firemage/input/run.sh
        fi
    elif [ -f /firemage/input/firemage/control-required ]; then
        printf '[firemage] requested guest service failed to start\n' >&2
        exit 1
    else
        printf '[firemage] optional live guest updates unavailable\n' >&2
    fi
elif [ -f /firemage/input/firemage/mounts.json ]; then
    exec /usr/local/bin/firemage-guest --workload /bin/sh /firemage/input/firemage/mount-workload.sh / /bin/sh /firemage/input/run.sh
fi
if [ -f /firemage/input/user-data ]; then
    /bin/sh /firemage/input/user-data
fi
set +e
/bin/sh /firemage/input/run.sh
exit $?
