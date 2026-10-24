"""Preserve source gateway neighbors through library and legacy snapshot APIs."""
import copy
import json
from pathlib import Path
import sys

from .harness import wait_for
from .ipv6_cases import gateway_neighbors, identity
from .security import socket_process


def cross_vm_legacy(guest, snapshot, before):
    harness = guest.harness
    original = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
    moved = copy.deepcopy(original)
    moved["network"] = harness.request("GET", f"/v1/networks/{guest.network['name']}/suggestion")
    target = copy.copy(guest)
    target.maps, target.map_sequence = [], 0
    target.vm = None
    try:
        harness.request("PUT", f"/v1/vms/{guest.vm}", moved)
        target_spec = copy.deepcopy(original)
        target_spec["services"] = []
        target_spec["name"] = f"v6-snapshot-target-{guest.vm[:8]}"
        target.vm = harness.request("POST", "/v1/vms", target_spec)["id"]
        harness.vms.append(target.vm)
        target.control = target.add("tcp", 10080, "ipv6")
        harness.request("POST", f"/v1/vms/{target.vm}/snapshots/restore", {"snapshot_id": snapshot})
        harness.action(target.vm, "resume")
        wait_for("cross-VM library snapshot", target.ready)
        restored_identity(target, before)
        harness.action(target.vm, "pause")
        paths = {"snapshot_path": "ipv6-legacy.state", "memory_path": "ipv6-legacy.memory"}
        harness.request("POST", f"/v1/vms/{target.vm}/actions", {"action": "snapshot", **paths})
        harness.action(target.vm, "stop")
        harness.request("POST", f"/v1/vms/{target.vm}/actions", {"action": "restore", **paths})
        assert harness.request("GET", f"/v1/vms/{target.vm}")["state"] == "paused"
        harness.action(target.vm, "resume")
        wait_for("legacy snapshot with inherited gateway MAC", target.ready)
        restored_identity(target, before)
        tagged_restore_recovery(target, before)
    finally:
        steps = []
        if target.vm:
            steps.extend((f"remove target service {service}", lambda service=service: target.remove(service))
                         for service in list(target.maps))
            steps.extend((("stop snapshot target", lambda: harness.action(target.vm, "stop")),
                          ("delete snapshot target", lambda: harness.request("DELETE", f"/v1/vms/{target.vm}"))))
        steps.append(("restore source definition", lambda: harness.request("PUT", f"/v1/vms/{guest.vm}", original)))
        cleanup(*steps)


def tagged_restore_recovery(guest, before):
    """A current tagged restore retains its inherited gateway MAC across daemon recovery."""
    harness = guest.harness
    alias = Path("/sys/class/net", "fm" + guest.vm.replace("-", "")[:10], "ifalias")
    saved = alias.read_text().strip()
    assert saved.startswith(f"fmtap1|{guest.vm}|") and saved.split("|")[5] == "a", saved
    socket = harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock"
    process = socket_process(socket)
    try:
        harness.stop_server()
        harness.start_server()
        wait_for("tagged snapshot daemon recovery", guest.ready)
        restored_identity(guest, before)
        assert socket_process(socket) == process, "snapshot recovery replaced the VMM"
        assert alias.read_text().strip() == saved, "snapshot routing ownership changed"
    finally:
        if harness.server is None:
            cleanup(("restart snapshot fixture daemon", harness.start_server))


def restored_identity(guest, before):
    restored = None
    try:
        restored = identity(guest)
        assert restored["token"] == before["token"], "snapshot restarted the guest workload"
        assert gateway_neighbors(guest, restored["network"]) == gateway_neighbors(guest, before["network"]), \
            "saved gateway MAC was replaced"
        if guest.attachment.get("address"):
            result = guest.call({"kind": "metadata"})
            assert result == {"ok": True, "value": "initial"}, result
    except AssertionError as error:
        error.add_note("Snapshot identities: " + json.dumps({"before": before, "after": restored}))
        raise


def cleanup(*steps):
    """Attempt every cleanup step and attach failures to the original exception."""
    primary = sys.exception()
    failure = None
    for label, action in steps:
        try:
            action()
        except Exception as error:
            if primary is not None:
                primary.add_note(f"Cleanup {label}: {error}")
            elif failure is None:
                failure = error
                failure.add_note(f"Cleanup step: {label}")
            else:
                failure.add_note(f"Cleanup {label}: {error}")
    if failure is not None:
        raise failure
