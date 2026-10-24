"""Measure reclaimed guest pages through a real jailed Firecracker process."""
import contextlib
import hashlib
import json
import os
import shutil
from pathlib import Path
import time

from .harness import wait_for
from .security import socket_process

MIB = 1024 * 1024
ALLOCATION_MIB = 128

SCRIPT = r'''set -eu
[ ! -e /firemage/input/firemage/control.json ]
set -- /sys/bus/virtio/drivers/virtio_balloon/virtio*
[ -d "$1" ]
mkdir /memory-reclaim
mount -t tmpfs -o size=192m tmpfs /memory-reclaim
printf 'RECLAIM_READY\n'
IFS= read -r command < /dev/ttyS0
[ "$command" = allocate ]
dd if=/dev/zero of=/memory-reclaim/held bs=1048576 count=128
printf 'RECLAIM_ALLOCATED\n'
IFS= read -r command < /dev/ttyS0
[ "$command" = release ]
rm /memory-reclaim/held
printf 'RECLAIM_RELEASED\n'
IFS= read -r command < /dev/ttyS0
[ "$command" = finish ]
printf 'RECLAIM_COMPLETE\n'
'''


def verify(harness):
    kernel = Path(os.environ["FIREMAGE_HARDWARE_KERNEL"]).resolve(strict=True)
    assert kernel.is_file(), "required candidate hardware kernel is missing"
    shutil.copyfile(kernel, harness.kernel_dir / "memory-reclaim")
    kernel_spec = {"kind": "kernel", "name": "memory-reclaim"}
    disabled = harness.define("reclaim-disabled", "sleep 300\n", kernel=kernel_spec)
    try:
        harness.action(disabled, "start")
        config = harness.request("POST", f"/v1/vms/{disabled}/firecracker",
                                 {"method": "GET", "path": "/vm/config"})
        assert config["status"] == 200 and config["body"].get("balloon") is None, config
    finally:
        harness.action(disabled, "stop")

    vm = harness.define("reclaim-enabled", SCRIPT, terminal=True, memory_mib=384,
                        memory_management={"reclaim": True}, kernel=kernel_spec)
    with kernel.open("rb") as image:
        kernel_sha = hashlib.file_digest(image, "sha256").hexdigest()
    evidence = {"allocation_mib": ALLOCATION_MIB, "configured_memory_mib": 384,
                "kernel_sha256": kernel_sha, "samples": []}
    try:
        harness.action(vm, "start")
        wait_for("kernel balloon driver and guest readiness",
                 lambda: "RECLAIM_READY" in harness.console(vm))
        config = harness.request("POST", f"/v1/vms/{vm}/firecracker",
                                 {"method": "GET", "path": "/vm/config"})
        assert config["status"] == 200, config
        assert config["body"]["machine-config"]["mem_size_mib"] == 384, config
        evidence["balloon"] = config["body"]["balloon"]
        assert evidence["balloon"]["amount_mib"] == 0, config
        assert evidence["balloon"]["free_page_reporting"] is True, config
        jail = harness.data / "jailer/firecracker" / vm / "root"
        pid = socket_process(jail / "api.sock")
        process = Path(f"/proc/{pid}")

        def rss(phase):
            assert (process / "root").samefile(jail), "VMM process identity changed"
            fields = dict(line.split(":", 1) for line in (process / "status").read_text().splitlines())
            value = int(fields["VmRSS"].split()[0]) * 1024
            evidence["samples"].append({"phase": phase, "bytes": value, "time": time.monotonic()})
            return value

        # Let boot-time free-page reporting settle before measuring a controlled allocation.
        start = time.monotonic()
        window = []

        def settled():
            now = time.monotonic()
            window.append((now, rss("baseline")))
            window[:] = [(when, value) for when, value in window if now - when <= 3]
            values = [value for _, value in window]
            if now - start >= 5 and max(values) - min(values) <= 4 * MIB:
                return min(values)
            return None

        baseline = wait_for("stable idle guest RSS", settled, 45)
        harness.request("POST", f"/v1/vms/{vm}/terminal", {"input": "allocate\n"})
        wait_for("guest memory allocation", lambda: "RECLAIM_ALLOCATED" in harness.console(vm))
        held = rss("held")
        growth = held - baseline
        evidence.update(baseline_bytes=baseline, held_bytes=held, growth_bytes=growth)
        assert growth >= ALLOCATION_MIB * MIB // 2, evidence
        harness.request("POST", f"/v1/vms/{vm}/terminal", {"input": "release\n"})
        wait_for("guest memory release", lambda: "RECLAIM_RELEASED" in harness.console(vm))
        # Measure relative to this VM's idle and held phases, allowing kernel bookkeeping noise.
        target = baseline + growth // 2
        released = wait_for("released guest pages returned to host",
                            lambda: (value if (value := rss("released")) <= target else None), 60)
        evidence["released_bytes"] = released
        harness.request("POST", f"/v1/vms/{vm}/terminal", {"input": "finish\n"})
        harness.state(vm, "stopped")
        assert "RECLAIM_COMPLETE" in harness.console(vm)
        print(f"PASS memory reclaim: RSS decreased {(held - released) // MIB} MiB", flush=True)
    finally:
        (harness.results / "memory-reclaim.json").write_text(json.dumps(evidence, indent=2))
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
