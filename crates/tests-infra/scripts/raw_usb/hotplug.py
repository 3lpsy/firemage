"""Connection epochs, ambiguous identities and per-device process failure."""
import json
import os
from pathlib import Path
import signal
import uuid

from vm.harness import wait_for
from vm.ipv6_management import response
from .cases import journal, wait_journal


def verify(fixture, guest, first, second, devices):
    first.stop_echo()
    second.stop_echo()
    guest.grants(devices)
    guest.open(first, "hotplug-before")
    guest.open(second, "hotplug-unrelated")
    previous = journal(fixture.harness, guest.vm)
    unplug(first)
    wait_journal("unplug revokes one exact lease", fixture.harness, guest.vm, lambda rows: len(rows) == 1, 20)
    assert "error" in guest.call({"op": "stream-exchange", "name": "hotplug-before"}, allow_error=True)
    guest.exchange("hotplug-unrelated")
    guest.call({"op": "stream-close", "name": "hotplug-before"})
    replug(first)
    wait_journal("durable device reconnect", fixture.harness, guest.vm, lambda rows: len(rows) == 2, 30)
    guest.open(first, "hotplug-after")
    guest.exchange("hotplug-unrelated")
    assert len({id for id, _, _ in previous} & {id for id, _, _ in journal(fixture.harness, guest.vm)}) == 1
    fixture.report["durable_hotplug_fresh_lease"] = True
    worker_crash(fixture, guest, first, second)
    first.stop_echo()
    second.stop_echo()
    guest.grants([])
    for name in ("hotplug-after", "hotplug-unrelated"):
        guest.call({"op": "stream-close", "name": name})
    ambiguous(fixture, guest, first, devices[0])
    print("PASS raw USB identity: durable replug, ambiguous serials, temporary expiry and one-worker failure isolation", flush=True)


def unplug(gadget):
    gadget.stop_echo()
    (gadget.root / "UDC").write_text("\n")
    wait_for("physical USB removal", lambda: gadget._find() is None)


def replug(gadget):
    (gadget.root / "UDC").write_text(gadget.controller)
    gadget.device = wait_for("physical USB reconnection", gadget._find)
    gadget.busid = gadget.device.name
    gadget.original_driver = Path("/sys/bus/usb/drivers/usb")
    gadget.devid = (int((gadget.device / "busnum").read_text()) << 16) | int((gadget.device / "devnum").read_text())


def worker_crash(fixture, guest, first, second):
    daemon = fixture.harness.server.pid
    children, pending, seen = [], [daemon], set()
    while pending:
        parent = pending.pop()
        if parent in seen:
            continue
        seen.add(parent)
        assert len(seen) <= 128, "unexpected daemon process tree"
        for task in Path(f"/proc/{parent}/task").iterdir():
            for value in (task / "children").read_text().split():
                pid = int(value)
                if pid in seen:
                    continue
                command = (Path("/proc") / value / "cmdline").read_bytes().split(b"\0")
                if len(command) > 1 and command[1] == b"--internal-hardware-worker":
                    children.append(pid)
                pending.append(pid)
    assert len(set(children)) == 2, children
    before = journal(fixture.harness, guest.vm)
    victim = children[0]
    identity = process(victim)
    handle = os.pidfd_open(victim)
    try:
        assert process(victim) == identity, "raw worker PID changed before pidfd opened"
        assert fixture.harness.server.poll() is None and is_descendant(victim, daemon), "raw worker lost owned daemon ancestry"
        command = (Path("/proc") / str(victim) / "cmdline").read_bytes().split(b"\0")
        assert command[1] == b"--internal-hardware-worker", "raw worker command changed"
        signal.pidfd_send_signal(handle, signal.SIGKILL)
    finally:
        os.close(handle)
    wait_journal("one raw worker replaced", fixture.harness, guest.vm, lambda after: len(after) == 2
             and len({id for id, _, _ in before} & {id for id, _, _ in after}) == 1, 30)
    results = [guest.call({"op": "stream-exchange", "name": name}, allow_error=True)
               for name in ("hotplug-after", "hotplug-unrelated")]
    assert sum("error" in result for result in results) == 1, results
    fixture.report["worker_sigkill_isolated"] = True


def ambiguous(fixture, guest, first, device):
    duplicate = fixture.gadget(first.serial)
    primary = None
    try:
        observations = wait_for("ambiguous USB identities", lambda: values if len(values := [item for item in fixture.inventory()["observations"]
            if item["identity"].get("serial") == first.serial and item["lifetime"] == "temporary"]) == 2 else None)
        reject_unavailable(guest, device, first.serial)
        assert first.verify_restored() and duplicate.verify_restored(), "rejected ambiguous grant changed host ownership"
        temporary = fixture.enroll_observation(observations[0], "raw-temporary")
        unplug(first)
        unplug(duplicate)
        replug(first)
        replug(duplicate)
        previous = {item["id"] for item in observations}
        wait_for("fresh ambiguous observations after replug", lambda: len(values := [item for item in fixture.inventory()["observations"]
            if item["identity"].get("serial") == first.serial and item["lifetime"] == "temporary"])
            == 2 and previous.isdisjoint(item["id"] for item in values))
        reject_unavailable(guest, temporary, first.serial)
        assert first.verify_restored() and duplicate.verify_restored(), "rejected expired grant changed host ownership"
        row = fixture.harness.request("GET", f"/v1/hardware/devices/{temporary['id']}")
        assert row["state"] == "expired", row
        fixture.report["duplicate_serial_requires_temporary"] = True
        fixture.report["temporary_replug_expires"] = True
        fixture.report["unavailable_grants_rejected_atomically"] = True
    except BaseException as error:
        primary = error
        raise
    finally:
        duplicate.__exit__(type(primary) if primary else None, primary, primary.__traceback__ if primary else None)
        fixture.report["duplicate_cleanup_errors"] = duplicate.cleanup_errors
        if not duplicate.cleanup_errors:
            fixture.gadgets.remove(duplicate)


def reject_unavailable(guest, device, serial):
    before = guest.status()
    assert not before["desired"]["grants"] and before["active_connections"] == 0, before
    assert not journal(guest.harness, guest.vm), "rejection check began with a physical lease"
    wait_for("previous raw attachment removed", lambda: not any(item["serial"] == serial
             for item in guest.call({"op": "status"})["devices"]), 15)
    desired = {**before["desired"], "grants": [{"id": str(uuid.uuid4()), "device": device["id"], "access": "raw-usb"}]}
    status, _, body = response(guest.harness, f"/v1/vms/{guest.vm}/hardware", token=guest.harness.token,
                               method="PUT", body={"revision": before["revision"], "desired": desired})
    assert status == 400, (status, body)
    assert "device observation is unavailable" in json.loads(body)["error"], body
    after = guest.status()
    for field in ("revision", "desired", "endpoints"):
        assert after[field] == before[field], f"rejected grant changed {field}: {after}"
    assert after["active_connections"] == 0 and not journal(guest.harness, guest.vm), after
    assert not any(item["serial"] == serial for item in guest.call({"op": "status"})["devices"]), "rejected grant attached a guest device"


def process(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[1]), int(fields[19])


def is_descendant(pid, ancestor):
    for _ in range(16):
        pid = process(pid)[0]
        if pid == ancestor:
            return True
        if pid <= 1:
            return False
    return False
