"""Graceful shutdown must preserve final guest writes and terminate keep-alive guests."""
import contextlib
import json
import os
import time

from .harness import wait_for


def verify(harness, rootfs):
    timings = []
    try:
        timings.append(verify_mounted(harness, rootfs, tty=False))
        timings.append(verify_mounted(harness, rootfs, tty=True))
        for managed in (True, False):
            verify_shell_only(harness, rootfs, timings, managed=managed)
    finally:
        (harness.results / "shutdown-timings.json").write_text(json.dumps(timings, indent=2))


def verify_mounted(harness, rootfs, *, tty):
    name = "shutdown-tty" if tty else "shutdown-mounted"
    source = harness.mount_root / name
    source.mkdir(mode=0o755)
    os.chown(source, harness.uid_base, harness.uid_base)
    mount = harness.request("POST", "/v1/mounts", {
        "name": name, "source": {"kind": "local", "path": str(source)},
        "ignore": ["ios/build", "!ios/build/device-testing.zip"],
    })
    mount_id = mount["id"]
    vm = None
    script = r'''set -eu
mkdir -p /workspace/ios/build
finish() {
    trap '' TERM INT
    printf 'SHUTDOWN_TERM_RECEIVED\n'
    sleep 2
    printf 'final-from-guest\n' > /workspace/ios/build/device-testing.zip
    printf 'private-output\n' > /workspace/ios/build/ignored.bin
    printf 'SHUTDOWN_FINAL_WRITE\n'
    exit 0
}
trap finish TERM
setsid /bin/sh -c 'trap "" TERM INT; printf "SHUTDOWN_STUBBORN_READY\n"; while :; do sleep 1; done' &
printf 'SHUTDOWN_WORKLOAD_READY\n'
while :; do sleep 1 & wait "$!"; done
'''
    if tty:
        script = "test -t 0 && test -t 1 || exit 1\n" + script
    else:
        script = "\n".join(line for line in script.splitlines() if not line.startswith("setsid "))
    try:
        extra = {"web_terminal": {}, "workload": {"tty": True, "tty_serial": True}} if tty else {}
        vm = harness.define(name, script, rootfs=rootfs, kind="persistent",
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
            mounts=[{"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}],
            **extra)
        harness.action(vm, "start", timeout=450)
        markers = ("SHUTDOWN_WORKLOAD_READY", "SHUTDOWN_STUBBORN_READY") if tty else ("SHUTDOWN_WORKLOAD_READY",)
        wait_for("shutdown workload readiness", lambda:
            all(marker in harness.console(vm) for marker in markers))
        started = time.monotonic()
        pending = harness.action(vm, "shutdown")
        if tty:
            operation = pending.get("shutdown_operation")
            assert pending["state"] == "running" and operation, pending
            current = harness.request("GET", f"/v1/vms/{vm}")
            assert current["shutdown_operation"]["id"] == operation["id"], current
            repeated = harness.action(vm, "shutdown")
            assert repeated["shutdown_operation"]["id"] == operation["id"], repeated
            try:
                harness.action(vm, "pause")
            except AssertionError as error:
                assert "HTTP 400:" in str(error) and "shutting down" in str(error).lower(), error
            else:
                raise AssertionError("pause accepted during graceful shutdown")
        stopped = harness.state(vm, "stopped", timeout=160 if tty else 45)
        elapsed = time.monotonic() - started
        assert not stopped.get("shutdown_operation"), stopped
        final = source / "ios/build/device-testing.zip"
        assert final.exists() and final.read_text() == "final-from-guest\n", (
            "VMM exited before its final mounted write reached the host", harness.console(vm))
        assert not (source / "ios/build/ignored.bin").exists()
        serial = harness.console(vm)
        assert "SHUTDOWN_FINAL_WRITE" in serial, serial
        assert "[firemage] final mount synchronization completed" in serial, serial
        assert "final mount synchronization did not complete" not in serial, serial
        assert "shutdown workload drain incomplete:" not in serial, serial
        assert "shutdown delivered to the managed workload supervisor" in serial, serial
        if not tty:
            assert "shutdown grace ended; killing remaining workload tasks" not in serial, serial
        print(f"PASS {name}: TERM final ZIP write, excluded sibling, managed shutdown and VMM exit in {elapsed:.2f}s"
              + (", including pending operation, idempotency, mutation guard and detached stubborn descendant"
                 if tty else " without waiting the termination deadline"), flush=True)
        return {"case": name, "elapsed_seconds": elapsed, "final_write_synced": True}
    finally:
        if vm:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount_id}")


def verify_shell_only(harness, rootfs, timings, *, managed):
    route = "managed" if managed else "power-key"
    for name, script in (
        ("active", "trap 'echo SHELL_TERM_RECEIVED; exit 0' TERM\n"
         "printf 'SHELL_SHUTDOWN_READY\\n'\nwhile :; do sleep 1 & wait \"$!\"; done\n"),
        ("keepalive", "printf 'SHELL_SHUTDOWN_READY\\n'\nexit 0\n"),
    ):
        vm = harness.define(f"shutdown-{route}-{name}", script, rootfs=rootfs, kind="persistent",
            guest_agent=managed,
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw")
        try:
            harness.action(vm, "start", timeout=450)
            marker = "guest remains running" if name == "keepalive" else "SHELL_SHUTDOWN_READY"
            wait_for("shell-only " + name, lambda: marker in harness.console(vm))
            started = time.monotonic()
            harness.action(vm, "shutdown")
            harness.state(vm, "stopped", timeout=45)
            elapsed = time.monotonic() - started
            serial = harness.console(vm)
            assert ("shutdown delivered to the managed workload supervisor" in serial) == managed, serial
            if managed:
                assert "shutdown grace ended; killing remaining workload tasks" not in serial, serial
            if name == "active":
                assert "SHELL_TERM_RECEIVED" in serial, serial
            timings.append({"case": f"shutdown-{route}-{name}", "elapsed_seconds": elapsed})
            print(f"PASS shutdown-{route}-{name}: VMM exit in {elapsed:.2f}s", flush=True)
        finally:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
    print(f"PASS {route} graceful shutdown: active workload and completed keep-alive guest", flush=True)
