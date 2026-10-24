"""Managed raw USB authorization, independent leases and lifecycle recovery."""
import json
from pathlib import Path
import time

from vm.database import read_snapshot, wait_snapshot
from vm.harness import wait_for
from .fixture import Fixture, Guest
from .classes import verify as classes
from .iso import verify as isochronous


def verify(harness):
    with Fixture(harness) as fixture:
        first, second = fixture.gadget(), fixture.gadget()
        devices = [fixture.enroll(first, "raw-first"), fixture.enroll(second, "raw-second")]
        guest = Guest(fixture, "raw-no-network")
        other = Guest(fixture, "raw-exclusive")
        assert guest.status()["raw_usb"]["state"] == "present", guest.status()
        assert all(port is None for port in guest.status()["endpoints"].values()), "networkless raw guest has service ports"
        assert guest.call({"op": "protected", "uid": 2000})["protected"]
        first.stop_echo()
        guest.grants(devices[:1])
        guest.open(first, "first")
        assert guest.call({"op": "access", "serial": first.serial, "uid": 2001})["denied"] == 2
        denied = other.grants(devices[:1], allow_error=True)
        assert denied["pending"] and denied["error"] and denied["active_connections"] == 0, denied
        guest.exchange("first")
        other.grants([])
        second.stop_echo()
        guest.grants(devices)
        guest.open(second, "second")
        guest.exchange("first")
        guest.grants(devices, recording=False)
        guest.exchange("first")
        guest.exchange("second")
        rows = harness.request("GET", f"/v1/vms/{guest.vm}/hardware/events?limit=50")["events"]
        before = len(rows)
        guest.grants(devices, recording=False)
        assert len(harness.request("GET", f"/v1/vms/{guest.vm}/hardware/events?limit=50")["events"]) == before
        first.stop_echo()
        guest.grants(devices[1:])
        assert "error" in guest.call({"op": "stream-exchange", "name": "first"}, allow_error=True)
        guest.call({"op": "stream-close", "name": "first"})
        guest.exchange("second")
        assert first.host_exchange() == 2816
        first.stop_echo()
        guest.grants(devices)
        guest.open(first, "readded")
        guest.exchange("second")
        fixture.report.update(no_network=True, two_device_isolation=True, exclusive_vm_lease=True,
                              live_recording=True, nonroot_raw_and_class=True, nonroot_denied=True)
        crash(harness, fixture, guest, first, second)
        snapshot(harness, fixture, guest, first, second)
        rows = wait_for("raw transfer counters", lambda: recorded(harness, guest.vm), 15)
        assert not any(key in json.dumps(rows) for key in ("payload", "PRIVATE KEY", "CERTIFICATE"))
        fixture.report["transfer_metadata"] = True
        first.stop_echo()
        second.stop_echo()
        guest.grants([])
        assert first.host_exchange() == second.host_exchange() == 2816
        for name in ("after-snapshot-one", "after-snapshot-two"):
            guest.call({"op": "stream-close", "name": name})
        classes(fixture, guest)
        from .hotplug import verify as hotplug
        hotplug(fixture, guest, first, second, devices)
        from .services import verify as services
        services(fixture)
        isochronous(fixture, guest)
    print("PASS raw USB: production managed/no-network guests, non-root image permissions, independent live leases, crash and snapshot recovery", flush=True)


def recorded(harness, vm):
    rows = harness.request("GET", f"/v1/vms/{vm}/hardware/events?limit=100")["events"]
    return rows if any(item["operation"] == "transfer" and item.get("raw_usb", {}).get("completed", 0) > 0 for item in rows) else None


def journal(harness, vm, *, deadline=None):
    database = harness.data / "firemage.db"
    return read_snapshot(database, "SELECT id,generation,stage FROM hardware_usb_leases WHERE vm_id=? ORDER BY id",
                         (vm,), deadline=time.monotonic() + 5 if deadline is None else deadline)


def wait_journal(description, harness, vm, predicate, timeout):
    return wait_snapshot(description, lambda deadline: journal(harness, vm, deadline=deadline), predicate, timeout)


def selected_devices(guest, serials):
    devices = guest.call({"op": "status"})["devices"]
    selected = {}
    for serial in serials:
        matches = [item for item in devices if item["serial"] == serial]
        if len(matches) != 1 or not matches[0]["nodes"]:
            return None
        selected[serial] = matches[0]
    return selected


def fresh_attachments(harness, guest, before, previous):
    old_ids = {id for id, _, _ in before}
    after = wait_journal("fresh attached USB leases", harness, guest.vm,
                     lambda rows: rows if len(rows) == len(previous)
                     and all(stage == "attached" for _, _, stage in rows)
                     and old_ids.isdisjoint(id for id, _, _ in rows) else None, 30)
    # VHCI detach queues USB-core removal; restored sysfs can still expose the old serial temporarily.
    current = wait_for("fresh guest USB device addresses", lambda: devices if (devices := selected_devices(guest, previous))
                       and all(devices[serial]["raw"] != old["raw"] for serial, old in previous.items()) else None, 30)
    assert journal(harness, guest.vm) == after, "USB leases changed during fresh guest enumeration"
    return {"before_leases": before, "after_leases": after, "before_devices": previous, "after_devices": current}


def crash(harness, fixture, guest, first, second):
    before = journal(harness, guest.vm)
    assert len(before) == 2 and all(stage == "attached" for _, _, stage in before), before
    previous = selected_devices(guest, (first.serial, second.serial))
    assert previous, "pre-crash guest devices are missing"
    evidence = {"before_leases": before, "before_devices": previous}
    fixture.report["daemon_recovery_devices"] = evidence
    groups = [Path("/sys/fs/cgroup") / (harness.cgroup_parent + "-usb") / ("usb-" + lease)
              for lease, _, _ in before]
    assert all("populated 1" in (group / "cgroup.events").read_text().splitlines() for group in groups)
    first.stop_echo()
    second.stop_echo()
    harness.server.kill()
    harness.server.wait(timeout=10)
    harness.server = None
    wait_for("USB descendants close after daemon SIGKILL", lambda: all(not group.exists()
             or "populated 0" in (group / "cgroup.events").read_text().splitlines() for group in groups), 10)
    assert "error" in guest.call({"op": "stream-exchange", "name": "readded"}, allow_error=True)
    assert "error" in guest.call({"op": "stream-exchange", "name": "second"}, allow_error=True)
    for name in ("readded", "second"):
        guest.call({"op": "stream-close", "name": name})
    harness.start_server()
    before_pid = guest.pid
    assert guest.refresh_transport() == before_pid, "daemon recovery replaced the running VMM"
    evidence.update(fresh_attachments(harness, guest, before, previous))
    assert all(not group.exists() for group in groups), "recovery retained obsolete worker cgroups"
    guest.open(first, "after-crash-one")
    guest.open(second, "after-crash-two")
    assert journal(harness, guest.vm) == evidence["after_leases"], "USB recovery replaced a fresh stream's lease"
    fixture.report["daemon_sigkill_revokes_both"] = True
    fixture.report["journal_recovery_fresh_leases"] = True


def snapshot(harness, fixture, guest, first, second):
    before = journal(harness, guest.vm)
    previous = selected_devices(guest, (first.serial, second.serial))
    assert previous, "pre-snapshot guest devices are missing"
    evidence = {"before_leases": before, "before_devices": previous}
    fixture.report["snapshot_recovery_devices"] = evidence
    first.stop_echo()
    second.stop_echo()
    harness.action(guest.vm, "pause")
    assert not journal(harness, guest.vm), "pause retained physical USB leases"
    assert first.host_exchange() == second.host_exchange() == 2816
    saved = harness.request("POST", f"/v1/vms/{guest.vm}/snapshots", {"alias": "raw-usb"})
    primary = None
    try:
        harness.action(guest.vm, "stop")
        first.stop_echo()
        second.stop_echo()
        harness.request("POST", f"/v1/vms/{guest.vm}/snapshots/restore", {"snapshot_id": saved["id"]})
        harness.action(guest.vm, "resume")
        guest.refresh_transport()
        assert guest.call({"op": "status"})["boot"] == guest.boot
        assert "error" in guest.call({"op": "stream-exchange", "name": "after-crash-one"}, allow_error=True)
        for name in ("after-crash-one", "after-crash-two"):
            guest.call({"op": "stream-close", "name": name})
        evidence.update(fresh_attachments(harness, guest, before, previous))
        guest.open(first, "after-snapshot-one")
        guest.open(second, "after-snapshot-two")
        assert journal(harness, guest.vm) == evidence["after_leases"], "snapshot recovery replaced a fresh stream's lease"
        fixture.report["snapshot_fresh_authority"] = True
    except BaseException as error:
        primary = error
        raise
    finally:
        try:
            harness.request("DELETE", f"/v1/snapshots/{saved['id']}")
        except Exception as error:
            fixture.report["snapshot_cleanup_error"] = str(error)
            if primary is None:
                raise
            primary.add_note(f"snapshot cleanup failed: {error}")
