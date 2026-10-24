"""Real Pending mutations, conflict resolution and shared-worker startup scheduling."""
from progress import case, run
import os
import hashlib
import time

from .harness import wait_for
from .mount_background_retry import verify as verify_retry


@case("Background shared workers and conflict policies")
def verify(harness, rootfs, create, owned, command, status, row, source_type, clients, vms):
    shared_busy(harness, rootfs, create, owned, status, row, source_type, clients, vms)
    verify_retry(harness, rootfs, create, owned, command, status, row, define, vms)
    for policy in ("host-wins", "vm-wins"):
        run("Pending conflict " + policy, pending_conflict, harness, rootfs, policy, create, owned, command, status, row,
                         source_type, clients, vms)


def define(harness, rootfs, name, mount, **extra):
    return harness.define(name, "echo BACKGROUND_CONFLICT_READY; while :; do sleep 1; done\n",
        kind="persistent", rootfs=rootfs, web_terminal={},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        mounts=[{"mount_id": mount, "guest_path": "/workspace", **extra}])


@case("Shared Background worker scheduling")
def shared_busy(harness, rootfs, create, owned, status, row, source_type, clients, vms):
    source = owned(harness, "background-shared-busy", {"payload": b"s" * 1048576})
    mount = create("background-shared-busy", {"kind": "remote", "endpoint_id": "shared-busy-client"},
                   limits={"max_bytes_per_second": 65536})
    first = define(harness, rootfs, "background-busy-first", mount, direction="host-to-vm")
    vms.append(first)
    harness.action(first, "start")
    clients.append(source_type(harness, mount, source, "shared-busy"))
    wait_for("shared worker starts initial transfer", lambda:
             row(status(harness, first), mount)["initial"] == "pending"
             and row(status(harness, first), mount)["health"] == "syncing")
    second = define(harness, rootfs, "background-busy-second", mount, direction="host-to-vm")
    vms.append(second)
    started = time.monotonic()
    assert harness.action(second, "start")["state"] == "running"
    assert time.monotonic() - started < 10, "Background boot waited for a shared busy worker"
    wait_for("second Background workload executes", lambda: "BACKGROUND_CONFLICT_READY" in harness.console(second))
    assert row(status(harness, second), mount)["initial"] == "pending"
    required = harness.define("background-busy-blocking",
        "echo BACKGROUND_SHARED_BLOCKING_READY; while :; do sleep 1; done\n", kind="persistent",
        rootfs=rootfs, boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        userdata="set -eu; test \"$(wc -c < /required/payload)\" = 1048576; echo BACKGROUND_SHARED_BLOCKING_USERDATA\n",
        mounts=[{"mount_id": mount, "guest_path": "/required", "startup": "blocking", "direction": "host-to-vm"}])
    vms.append(required)
    assert harness.action(required, "start", timeout=450)["state"] == "running"
    assert row(status(harness, required), mount)["initial"] == "complete"
    wait_for("shared Blocking userdata sees completed bytes", lambda:
             "BACKGROUND_SHARED_BLOCKING_USERDATA" in harness.console(required))
    for vm in (first, second):
        wait_for("shared Background pass eventually completes", lambda vm=vm:
                 row(status(harness, vm), mount)["initial"] == "complete", 180)
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
    for vm in (first, second, required):
        harness.action(vm, "stop")


def atomic(harness, source, path, contents):
    stage = harness.mount_root / (source.name + "-" + path + ".stage")
    stage.write_bytes(contents)
    os.chown(stage, harness.uid_base, harness.uid_base)
    stage.replace(source / path)


def pending_conflict(harness, rootfs, policy, create, owned, command, status, row,
                     source_type, clients, vms):
    source = owned(harness, "background-" + policy, {"payload": b"p" * 524288,
        "conflict": b"host-initial\n", "host-to-rename": b"host-rename\n", "host-to-remove": b"host-remove\n"})
    mount = create("background-" + policy, {"kind": "remote", "endpoint_id": policy + "-client"},
        conflict_policy=policy, limits={"max_bytes_per_second": 65536})
    vm = define(harness, rootfs, "background-conflict-" + policy, mount)
    vms.append(vm)
    harness.action(vm, "start")
    code, output = command(harness, vm,
        "printf 'guest-initial\\n' > /workspace/conflict; "
        "printf 'guest-rename\\n' > /workspace/guest-to-rename; "
        "printf 'guest-remove\\n' > /workspace/guest-to-remove")
    assert code == 0, (code, output)
    assert row(status(harness, vm), mount)["initial"] == "pending"
    clients.append(source_type(harness, mount, source, policy))
    wait_for(policy + " initial transfer is Pending", lambda:
             row(status(harness, vm), mount)["initial"] == "pending"
             and row(status(harness, vm), mount)["health"] == "syncing")
    atomic(harness, source, "conflict", b"host-pending\n")
    atomic(harness, source, "host-created", b"host-created-atomic\n")
    (source / "host-to-rename").replace(source / "host-renamed")
    (source / "host-to-remove").unlink()
    code, output = command(harness, vm,
        "set -eu; printf 'guest-pending-value\\n' > /tmp/conflict-stage; "
        "mv /tmp/conflict-stage /workspace/conflict; "
        "printf 'guest-created-atomic\\n' > /tmp/create-stage; mv /tmp/create-stage /workspace/guest-created; "
        "mv /workspace/guest-to-rename /workspace/guest-renamed; rm /workspace/guest-to-remove")
    assert code == 0, (code, output)
    assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
    # Reads during capture/apply must see either no payload or its complete atomic contents.
    observed_pending = 0
    for _ in range(4):
        if row(status(harness, vm), mount)["initial"] != "pending":
            break
        observed_pending += 1
        code, output = command(harness, vm,
            "if [ -e /workspace/payload ]; then test \"$(wc -c < /workspace/payload)\" = 524288 "
            "&& test \"$(tr -d p < /workspace/payload | wc -c)\" = 0; fi")
        assert code == 0, (policy, "partial initial payload became visible", code, output)
    assert observed_pending, "initial transfer completed before the Pending visibility checks"
    winner = b"host-pending\n" if policy == "host-wins" else b"guest-pending-value\n"
    expected = {"conflict": winner, "host-created": b"host-created-atomic\n",
        "guest-created": b"guest-created-atomic\n", "host-renamed": b"host-rename\n", "guest-renamed": b"guest-rename\n"}
    removed = ("host-to-remove", "guest-to-remove", "host-to-rename", "guest-to-rename")
    guest_checks = ["set -eu"]
    for path, data in expected.items():
        guest_checks.extend([
            f"if [ ! -f /workspace/{path} ]; then echo MOUNT_PENDING; exit 0; fi",
            f"digest=$(sha256sum /workspace/{path})",
            f'[ "${{digest%% *}}" = {hashlib.sha256(data).hexdigest()} ] || '
            "{ echo MOUNT_PENDING; exit 0; }",
        ])
    for path in removed:
        guest_checks.append(f"if [ -e /workspace/{path} ] || [ -L /workspace/{path} ]; "
                            "then echo MOUNT_PENDING; exit 0; fi")
    guest_checks.append("echo MOUNT_CONVERGED")
    guest_check = "\n".join(guest_checks)

    def converged():
        if any(not (source / path).is_file() or (source / path).read_bytes() != data for path, data in expected.items()):
            return False
        if any((source / path).exists() or (source / path).is_symlink() for path in removed):
            return False
        code, output = command(harness, vm, guest_check, timeout=15)
        assert code == 0, (policy, "guest convergence check failed", code, output)
        return "MOUNT_CONVERGED" in output.splitlines()

    # Initial completion is sticky; a later pass may still be applying a deferred conflict.
    wait_for(policy + " Pending mutations converge on source and guest", converged, 180)
    wait_for(policy + " completed initial pass", lambda: row(status(harness, vm), mount)["initial"] == "complete", 180)
    harness.action(vm, "stop")
