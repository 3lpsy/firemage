"""Fresh enumeration and pre-cleanup evidence for raw USB lifecycle acceptance."""
import contextlib
import json
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from raw_usb import cases, classes_guest
from raw_usb.fixture import Fixture
from usbip import iso_guest
with patch.dict(sys.modules, {"raw_classes": classes_guest, "raw_iso": iso_guest}):
    from raw_usb import permissions


def device(serial, number, nodes=True):
    return {"serial": serial, "raw": f"/dev/bus/usb/001/{number:03}",
            "nodes": [f"/dev/ttyACM{number}"] if nodes else [], "device": f"/sys/vhci_hcd.0/usb1/1-{serial}"}


class FreshRecovery(unittest.TestCase):
    def test_waits_for_new_leases_and_both_new_unique_guest_addresses(self):
        previous = {"one": device("one", 2), "two": device("two", 3)}
        current = {"one": device("one", 4), "two": device("two", 5)}
        before = [("old-one", 1, "attached"), ("old-two", 2, "attached")]
        after = [("new-one", 3, "attached"), ("new-two", 4, "attached")]
        pending = [("new-one", 3, "attached"), ("new-two", 4, "pending")]
        statuses = [[*previous.values()], [current["one"], previous["two"]],
                    [*current.values(), device("two", 3, nodes=False)], [*current.values()]]
        guest = SimpleNamespace(vm="vm", call=Mock(side_effect=[{"devices": devices} for devices in statuses]))
        probes = []

        def wait(description, probe, timeout):
            self.assertEqual(timeout, 30)
            for _ in range(4):
                value = probe()
                probes.append((description, bool(value)))
                if value:
                    return value
            self.fail(f"{description} did not become ready")

        with patch.object(cases, "journal", side_effect=[before, pending, after, after]), \
             patch.object(cases, "wait_for", side_effect=wait), \
             patch.object(cases, "wait_journal", side_effect=lambda description, harness, vm, predicate, timeout:
                          wait(description, lambda: predicate(cases.journal(harness, vm)), timeout)):
            evidence = cases.fresh_attachments(None, guest, before, previous)
        self.assertEqual([ready for _, ready in probes], [False, False, True, False, False, False, True])
        self.assertEqual(evidence, {"before_leases": before, "after_leases": after,
                                    "before_devices": previous, "after_devices": current})

    def test_lease_churn_after_fresh_enumeration_fails_instead_of_reopening(self):
        previous = {"one": device("one", 2)}
        after = [("new", 2, "attached")]
        guest = SimpleNamespace(vm="vm", call=Mock(return_value={"devices": [device("one", 3)]}))
        with patch.object(cases, "journal", side_effect=[after, [("another", 3, "attached")]]), \
             patch.object(cases, "wait_for", side_effect=lambda _description, probe, _timeout: probe()), \
             patch.object(cases, "wait_journal", side_effect=lambda _description, harness, vm, predicate, _timeout:
                          predicate(cases.journal(harness, vm))):
            with self.assertRaisesRegex(AssertionError, "leases changed"):
                cases.fresh_attachments(None, guest, [("old", 1, "attached")], previous)


class FailureEvidence(unittest.TestCase):
    def test_failure_evidence_survives_vm_deletion_and_failed_guest_probe(self):
        for probe_failure in (False, True):
            with self.subTest(probe_failure=probe_failure), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                data, results, vm = root / "data", root / "results", str(uuid4())
                logs = data / "vms" / vm
                logs.mkdir(parents=True)
                results.mkdir()
                (results / "vm-server.log").write_bytes(b"discarded prefix" + b"worker error\n" * 2000)
                (logs / "serial.log").write_text("old disconnect followed by new enumeration\n")
                with contextlib.closing(sqlite3.connect(data / "firemage.db")) as db, db:
                    db.execute("CREATE TABLE vm_hardware (vm_id TEXT, revision INTEGER, pending INTEGER, error TEXT)")
                    db.execute("INSERT INTO vm_hardware VALUES (?, ?, ?, ?)", (vm, 4, 0, None))
                    db.execute("CREATE TABLE hardware_usb_leases (vm_id TEXT, id TEXT, generation INTEGER, stage TEXT, error TEXT)")
                    db.execute("INSERT INTO hardware_usb_leases VALUES (?, ?, ?, ?, ?)", (vm, "lease", 8, "attached", None))
                    db.execute("CREATE TABLE hardware_events (id INTEGER, vm_id TEXT, detail TEXT)")
                    db.execute("INSERT INTO hardware_events VALUES (?, ?, ?)", (1, vm, json.dumps({"operation": "attach"})))
                harness = SimpleNamespace(data=data, results=results, env={}, server=object(),
                    cgroup_parent="absent-" + uuid4().hex, start_server=Mock(), stop_server=Mock())
                fixture = Fixture(harness)
                order = []

                def probe(request, *, allow_error, timeout):
                    order.append("diagnostics")
                    self.assertEqual((request, allow_error, timeout), ({"op": "diagnostics"}, True, 5))
                    if probe_failure:
                        raise TimeoutError("probe unavailable")
                    return {"devices": [], "vhci": "FREE", "kernel": "disconnect"}

                def close():
                    order.append("delete")
                    shutil.rmtree(logs)
                    (data / "firemage.db").unlink()
                    (results / "vm-server.log").write_text("")

                fixture.guests = [SimpleNamespace(vm=vm, data=data, call=probe, close=close)]
                primary = AssertionError("fresh stream failed")
                fixture.__exit__(type(primary), primary, None)
                report = json.loads((results / fixture.report_name).read_text())
                self.assertEqual(order, ["diagnostics", "delete"])
                self.assertEqual(report["failure"]["error"], str(primary))
                self.assertEqual(report["failure"]["daemon_log"], (b"worker error\n" * 2000)[-16384:].decode())
                self.assertEqual(report["cleanup_errors"], [])
                evidence = report["failure"]["guests"][0]
                self.assertEqual(evidence["host"]["hardware"], {"revision": 4, "pending": 0, "error": None})
                self.assertEqual(evidence["host"]["leases"][0]["stage"], "attached")
                self.assertEqual(evidence["host"]["events"], [{"operation": "attach"}])
                self.assertEqual((results / f"vm-{vm}-serial.log").read_text(),
                                 "old disconnect followed by new enumeration\n")
                if probe_failure:
                    self.assertEqual(evidence["guest_error"], "probe unavailable")
                else:
                    self.assertEqual(evidence["guest"]["kernel"], "disconnect")


class GuestEnumeration(unittest.TestCase):
    def test_only_disappearance_during_sysfs_reads_is_ignored(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary) / "vhci_hcd.0"
            root.mkdir()
            gone, live = root / "gone", root / "live"
            for path in (gone, live):
                path.mkdir()
                (path / "serial").write_text(path.name)
            (live / "busnum").write_text("1")
            (live / "devnum").write_text("4")
            (live / "interface/tty/ttyACM0").mkdir(parents=True)
            real_path = permissions.Path
            with patch.object(permissions, "Path", side_effect=lambda value: root if value == "/sys/bus/usb/devices" else real_path(value)):
                self.assertEqual([item["serial"] for item in permissions.devices()], ["live"])
                (live / "devnum").write_text("bad-number")
                with self.assertRaises(ValueError):
                    permissions.devices()


if __name__ == "__main__":
    unittest.main()
