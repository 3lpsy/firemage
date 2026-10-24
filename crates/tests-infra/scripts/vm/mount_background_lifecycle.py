"""Real mixed boot barriers, failed-pause cleanup and unsuccessful final-flush reporting."""
from progress import case
import time

from .harness import wait_for


@case("Background mixed boot, pause and final-drain timeout")
def verify(harness, rootfs, create, owned, command, status, row, source_type, clients, vms):
    path = owned(harness, "background-blocking", {"payload": b"b" * (512 * 1024)})
    blocking = create("background-explicit-blocking", {"kind": "remote", "endpoint_id": "blocking-client"},
                      limits={"max_bytes_per_second": 65536})
    absent = create("background-unavailable", {"kind": "remote", "endpoint_id": "unavailable-client"})
    clients.append(source_type(harness, blocking, path, "blocking"))
    wait_for("Blocking source connection", lambda: (harness.request("GET", f"/v1/mounts/{blocking}/status") or {}).get("source_connected"))
    vm = harness.define("background-mixed-boot", "echo BACKGROUND_BLOCKING_MAIN; while :; do sleep 1; done\n",
        kind="persistent", rootfs=rootfs, web_terminal={},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        userdata="set -eu; test \"$(wc -c < /required/payload)\" = 524288; echo BACKGROUND_BLOCKING_USERDATA\n",
        mounts=[{"mount_id": blocking, "guest_path": "/required", "startup": "blocking", "direction": "host-to-vm"},
                {"mount_id": absent, "guest_path": "/optional", "direction": "host-to-vm"}])
    vms.append(vm)
    started = time.monotonic()
    assert harness.action(vm, "start", timeout=450)["state"] == "running"
    assert time.monotonic() - started >= 2, "Blocking start did not await the rate-limited initial pass"
    wait_for("Blocking userdata sees complete input", lambda: "BACKGROUND_BLOCKING_MAIN" in harness.console(vm))
    view = status(harness, vm)
    assert row(view, blocking)["initial"] == "complete" and row(view, absent)["initial"] == "pending", view
    assert "BACKGROUND_BLOCKING_USERDATA" in harness.console(vm)
    # An unavailable Background binding still prevents a frozen snapshot from claiming readiness.
    started = time.monotonic()
    try:
        harness.action(vm, "pause")
    except AssertionError:
        pass
    else:
        raise AssertionError("pause accepted an unavailable mount without full reconciliation")
    assert time.monotonic() - started < 65, "failed pause exceeded its shared lifecycle budget"
    assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
    code, output = command(harness, vm, "echo BACKGROUND_PAUSE_ABORT_THAWED")
    assert code == 0 and "BACKGROUND_PAUSE_ABORT_THAWED" in output, (code, output)
    assert status(harness, vm)["phase"] == "active", status(harness, vm)
    harness.action(vm, "stop")
    job = harness.define("background-final-timeout", "echo BACKGROUND_TIMEOUT_EXIT; exit 11\n",
        rootfs=rootfs, boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        mounts=[{"mount_id": absent, "guest_path": "/out", "direction": "vm-to-host"}])
    vms.append(job)
    started = time.monotonic()
    harness.action(job, "start")
    harness.state(job, "stopped", timeout=160)
    elapsed = time.monotonic() - started
    assert 110 <= elapsed < 165, f"one-shot final drain did not use one bounded VM-set deadline: {elapsed}"
    assert harness.output(job, "exit-code") == b"11\n", harness.console(job)
    assert harness.output(job, "mount-sync-warning") == b"final-sync-incomplete\n"
    assert "final mount synchronization did not complete" in harness.console(job), harness.console(job)
