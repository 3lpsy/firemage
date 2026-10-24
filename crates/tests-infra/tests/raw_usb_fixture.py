"""Check VM identity lookup and partial raw-guest cleanup without KVM."""
import os
from pathlib import Path
import socket
import sqlite3
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from raw_usb.fixture import Guest, vm_process
from raw_usb.direct import DirectGuest
from raw_usb import classes


class VmLookup(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.data = Path(self.temporary.name)
        self.vm = "7d019cc2-95df-4100-a7c1-81dab998af6e"
        self.jail = self.data / "jailer/firecracker" / self.vm / "root"
        self.jail.parent.mkdir(parents=True)
        self.jail.symlink_to("/", target_is_directory=True)
        (self.data / "sockets").mkdir()
        self.listener("6246af0ef6c2.sock")
        pid = os.getpid()
        start = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()[19]
        boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
        self.identity = f"{boot}:{start}"
        self.db = sqlite3.connect(self.data / "firemage.db")
        self.addCleanup(self.db.close)
        self.db.execute("CREATE TABLE vms (id TEXT PRIMARY KEY, socket TEXT, pid INTEGER, process_start TEXT)")
        self.db.execute("INSERT INTO vms VALUES (?, ?, ?, ?)", (self.vm, str(self.path), pid, self.identity))
        self.db.commit()

    def listener(self, name):
        self.path = self.data / "sockets" / name
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.addCleanup(listener.close)
        listener.bind(str(self.path))
        listener.listen(4)

    def test_uses_persisted_random_socket_and_refreshes_after_replacement(self):
        self.assertEqual(vm_process(self.data, self.vm), os.getpid())
        self.listener("f5195dd77bd8.sock")
        self.db.execute("UPDATE vms SET socket=? WHERE id=?", (str(self.path), self.vm))
        self.db.commit()
        self.assertEqual(vm_process(self.data, self.vm), os.getpid())
        with self.assertRaisesRegex(AssertionError, "no running process identity"):
            vm_process(self.data, "unrelated-vm")

    def test_rejects_wrong_socket_peer_and_stale_process_identity(self):
        for pid, started, message in ((os.getpid() + 100000, self.identity, "different process"),
                                      (os.getpid(), "old-boot:1", "identity changed"),
                                      (None, None, "no running process identity")):
            with self.subTest(pid=pid, started=started):
                self.db.execute("UPDATE vms SET pid=?,process_start=? WHERE id=?", (pid, started, self.vm))
                self.db.commit()
                with self.assertRaisesRegex(AssertionError, message):
                    vm_process(self.data, self.vm)

    def test_rejects_a_process_outside_the_expected_vm_jail(self):
        self.jail.unlink()
        self.jail.mkdir()
        with self.assertRaisesRegex(AssertionError, "different jail"):
            vm_process(self.data, self.vm)


class GuestCleanup(unittest.TestCase):
    def guest(self, failures=(), *, endpoints=None):
        guest = Guest.__new__(Guest)
        guest.vm = "partial-guest"
        calls = []
        endpoints = endpoints or {"usbmuxd": None, "bluetooth": None}

        def request(method, path, body=None):
            calls.append(method)
            self.assertEqual(path, "/v1/vms/partial-guest" + ("" if method == "DELETE" else "/hardware"))
            if method in failures:
                raise RuntimeError(f"{method} failed")
            if method == "GET":
                return {"revision": 3, "desired": {"grants": []}, "endpoints": endpoints}
            if method == "PUT":
                self.assertEqual(body, {"revision": 3, "desired": {"grants": [], "recording": False}})
                return {"error": None, "endpoints": endpoints}

        def action(vm, operation):
            self.assertEqual((vm, operation), ("partial-guest", "stop"))
            calls.append(operation)
            if operation in failures:
                raise RuntimeError("stop failed")

        guest.harness = SimpleNamespace(request=request, action=action, vms=[guest.vm])
        guest.call = Mock(side_effect=AssertionError("cleanup must not contact the guest"))
        return guest, calls

    def test_cleanup_before_probe_initialization_never_contacts_guest(self):
        guest, calls = self.guest()
        guest.close()
        guest.close()
        self.assertEqual(calls, ["GET", "PUT", "stop", "DELETE"])
        self.assertIsNone(guest.vm)
        self.assertEqual(guest.harness.vms, [])
        guest.call.assert_not_called()

    def test_revoke_and_stop_failures_do_not_skip_delete(self):
        guest, calls = self.guest(("PUT", "stop"))
        with self.assertRaisesRegex(AssertionError, "revoke: PUT failed.*stop: stop failed"):
            guest.close()
        self.assertEqual(calls, ["GET", "PUT", "stop", "DELETE"])
        self.assertIsNone(guest.vm)
        self.assertEqual(guest.harness.vms, [])

    def test_mixed_guest_cleanup_preserves_service_port_reservations(self):
        guest, calls = self.guest(endpoints={"usbmuxd": 23456, "bluetooth": None})
        guest.close()
        self.assertEqual(calls, ["GET", "PUT", "stop", "DELETE"])
        self.assertIsNone(guest.vm)

    def test_failed_delete_retains_vm_for_outer_cleanup(self):
        guest, calls = self.guest(("DELETE",))
        with self.assertRaisesRegex(AssertionError, "delete: DELETE failed"):
            guest.close()
        self.assertEqual(calls, ["GET", "PUT", "stop", "DELETE"])
        self.assertEqual(guest.vm, "partial-guest")
        self.assertEqual(guest.harness.vms, [guest.vm])


class DirectFailure(unittest.TestCase):
    def test_failure_report_retains_hardware_startup_error_and_lease_stage(self):
        with tempfile.TemporaryDirectory() as temporary:
            data = Path(temporary)
            with sqlite3.connect(data / "firemage.db") as db:
                db.execute("CREATE TABLE vm_hardware (vm_id TEXT, revision INTEGER, pending INTEGER, error TEXT)")
                db.execute("INSERT INTO vm_hardware VALUES (?, ?, ?, ?)", ("vm", 3, 1, "guest helper unavailable"))
                db.execute("CREATE TABLE hardware_usb_leases (vm_id TEXT, id TEXT, generation INTEGER, stage TEXT)")
                db.execute("INSERT INTO hardware_usb_leases VALUES (?, ?, ?, ?)", ("vm", "lease", 9, "pending"))
            guest = DirectGuest.__new__(DirectGuest)
            guest.data, guest.vm, guest.fixture = data, "vm", SimpleNamespace(report={})
            guest.record_failure(AssertionError("device enumeration failed"))
            self.assertEqual(guest.fixture.report["direct_failure"], {
                "error": "device enumeration failed",
                "hardware": {"revision": 3, "pending": 1, "error": "guest helper unavailable"},
                "leases": [("lease", 9, "pending")]})


class ClassFailure(unittest.TestCase):
    def test_network_receives_denial_callback_after_other_class_permission_checks(self):
        fixture = SimpleNamespace(enroll=Mock(return_value={"id": "test-device"}), report={})
        device = MagicMock()
        device.__enter__.return_value = SimpleNamespace(serial="test-serial")
        device.__exit__.return_value = False

        def call(request):
            if request["op"] == "access":
                return {"denied": 1}
            if request["op"] == "hid-open":
                return {"opened": True}
            return {"interrupt_bytes": 8, "bulk_bytes": 4096, "storage_bytes": 4096, "uid": 2000}

        guest = SimpleNamespace(grants=Mock(), call=call)

        def network(_fixture, _guest, _physical, _device, callback):
            self.assertIs(callback, classes.denied)
            self.assertEqual(set(fixture.report), {"hid", "vendor", "storage"})

        with patch.object(classes, "Device", return_value=device), \
             patch.object(classes, "wait_for", return_value=True), \
             patch.object(classes, "hid", side_effect=lambda _physical, payload: payload), \
             patch.object(classes, "mounted_busy"), \
             patch("builtins.print"), \
             patch.object(classes, "network_busy", side_effect=network) as network_case:
            classes.verify(fixture, guest)
        network_case.assert_called_once()

    def test_diagnostics_precede_revoke_and_failures_preserve_enumeration_error(self):
        for secondary_failure in (False, True):
            with self.subTest(secondary_failure=secondary_failure):
                order = []
                primary = AssertionError("guest USB class enumeration failed")
                fixture = SimpleNamespace(enroll=Mock(return_value={"id": "test-device"}), report={})
                device = MagicMock()
                device.__enter__.return_value = SimpleNamespace(serial="test-serial")
                device.__exit__.return_value = False

                def grants(devices):
                    order.append("attach" if devices else "revoke")
                    if not devices and secondary_failure:
                        raise RuntimeError("revoke failed")

                def status():
                    order.append("hardware")
                    if secondary_failure:
                        raise RuntimeError("status failed")
                    return {"error": None}

                def diagnostic(request, allow_error=False):
                    order.append("guest")
                    self.assertEqual(request, {"op": "diagnostics"})
                    return {"devices": [], "partitions": "no partitions", "kernel": "USB storage attached"}

                guest = SimpleNamespace(grants=grants, status=status, call=diagnostic)
                with patch.object(classes, "Device", return_value=device), \
                     patch.object(classes, "wait_for", side_effect=primary):
                    with self.assertRaises(AssertionError) as caught:
                        classes.verify(fixture, guest)
                self.assertIs(caught.exception, primary)
                self.assertEqual(order, ["attach", "hardware", "guest", "revoke"])
                evidence = fixture.report["class_failure"]
                self.assertEqual(evidence["kind"], "hid")
                self.assertEqual(evidence["error"], str(primary))
                self.assertEqual(evidence["guest"]["kernel"], "USB storage attached")
                if secondary_failure:
                    self.assertEqual(evidence["hardware_error"], "status failed")
                    self.assertEqual(fixture.report["class_cleanup_errors"], ["revoke failed"])
                    self.assertIn("revocation failed", primary.__notes__[0])


if __name__ == "__main__":
    unittest.main()
