"""A stopped managed root disk grows without losing files, including guest capacity."""
import contextlib
import json
import re

from .harness import wait_for


def verify(harness, rootfs):
    script = r'''set -eu
count=0
if [ -f /root/growth-count ]; then count=$(cat /root/growth-count); fi
count=$((count + 1))
printf '%s\n' "$count" > /root/growth-count
sync
printf 'ROOT_GROWTH %s %s %s\n' "$count" "$(cat /sys/class/block/vda/size)" "$(stat -f -c '%b %S' /)"
'''
    vm = harness.define("root-disk-growth", script, kind="persistent",
        rootfs=dict(rootfs, size_mib=32768),
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw")
    disk = harness.data / "vms" / vm / "rootfs.ext4"
    measurements = []
    try:
        measurements.append(boot(harness, vm, 1, 32768))
        before = disk.stat()
        current = harness.request("GET", f"/v1/vms/{vm}")
        spec = dict(current["spec"], rootfs=dict(current["spec"]["rootfs"], size_mib=65536))
        edited = harness.request("PUT", f"/v1/vms/{vm}", spec)
        assert edited["state"] == "stopped", edited
        measurements.append(boot(harness, vm, 2, 65536))
        after = disk.stat()
        assert before.st_ino == after.st_ino, "growth replaced the existing root disk"
        assert after.st_size == 65536 * 1024 * 1024, after
        assert after.st_blocks * 512 < after.st_size, "growth lost sparse allocation"
        print("PASS root disk growth: 32 to 64 GiB, guest block device and filesystem expanded, "
              "guest-written data preserved on the same sparse disk", flush=True)
    finally:
        (harness.results / "root-growth.json").write_text(json.dumps(measurements, indent=2))
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")


def boot(harness, vm, count, size_mib):
    harness.action(vm, "start", timeout=450)
    pattern = re.compile(rf"^ROOT_GROWTH {count} (\d+) (\d+) (\d+)\r?$", re.MULTILINE)
    match = wait_for("grown root filesystem capacity", lambda: pattern.search(harness.console(vm)))
    sectors, blocks, block_size = map(int, match.groups())
    capacity = size_mib * 1024 * 1024
    assert sectors * 512 == capacity, (sectors, capacity)
    assert capacity * 0.9 < blocks * block_size <= capacity, (blocks, block_size, capacity)
    harness.action(vm, "shutdown")
    harness.state(vm, "stopped", timeout=45)
    return {"boot": count, "capacity_bytes": sectors * 512,
            "filesystem_bytes": blocks * block_size, "guest_data_preserved": count > 1}
