"""Check vendor control bounds and retain cleanup ownership after process or mount failures."""
import errno
import io
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from usbip.functionfs import FunctionFs
from usbip.devices import Device
from usbip import functionfs_worker as worker


def event(kind, request, length):
    return struct.pack("<BBHHH", kind, request, 0, 0, length) + bytes([4, 0, 0, 0])


class VendorFixture(unittest.TestCase):
    def test_failed_responder_stop_preserves_bound_gadget_and_mount(self):
        with tempfile.TemporaryDirectory() as temporary:
            device = Device("vendor")
            device.root = Path(temporary) / "gadget"
            device.root.mkdir()
            (device.root / "UDC").write_text("dummy_udc.0")
            device.directory = device.temporary = Path(temporary) / "owned"
            device.directory.mkdir()
            device.function = Path("ffs.test")
            device.userspace = FunctionFs(device)
            device.userspace.path.mkdir()
            process = Mock()
            process.poll.return_value = None
            process.wait.side_effect = subprocess.TimeoutExpired("worker", 10)
            device.userspace.process, device.userspace.mounted = process, True
            with patch("usbip.functionfs.subprocess.run") as command:
                with self.assertRaisesRegex(AssertionError, "cleanup failed"):
                    device.__exit__(None, None, None)
                command.assert_not_called()
            self.assertEqual((device.root / "UDC").read_text(), "dummy_udc.0")
            self.assertIs(device.userspace.process, process)
            self.assertTrue(device.userspace.path.is_dir())

    def test_control_echo_and_oversized_requests_stall_without_reading_payload(self):
        payload = b"bounded vendor data\0\xff"
        responses = [event(0x40, 0x5b, len(payload)), payload,
                     event(0xc0, 0x5c, len(payload)), event(0xc0, 0x5c, 4097),
                     OSError(errno.EL2HLT, "stalled"), EOFError()]
        with patch.object(worker.os, "read", side_effect=responses) as read, \
             patch.object(worker.os, "write", return_value=len(payload)) as write:
            with self.assertRaises(EOFError):
                worker.control(17)
        self.assertEqual(write.call_args_list, [unittest.mock.call(17, payload)])
        self.assertIn(unittest.mock.call(17, 1), read.call_args_list)
        self.assertNotIn(unittest.mock.call(17, 4097), read.call_args_list)

    def test_live_process_prevents_unmount_and_keeps_cleanup_handle(self):
        with tempfile.TemporaryDirectory() as temporary:
            device = SimpleNamespace(directory=Path(temporary), function=Path("ffs.test"))
            fixture = FunctionFs(device)
            fixture.path.mkdir()
            process = Mock()
            process.poll.return_value = None
            process.wait.side_effect = subprocess.TimeoutExpired("worker", 10)
            fixture.process, fixture.mounted = process, True
            with patch("usbip.functionfs.subprocess.run") as command:
                with self.assertRaises(AssertionError):
                    fixture.close()
                command.assert_not_called()
            self.assertIs(fixture.process, process)
            self.assertTrue(fixture.mounted)
            self.assertTrue(fixture.path.is_dir())
            process.wait.side_effect = None
            with patch("usbip.functionfs.subprocess.run"):
                fixture.close()
            self.assertFalse(fixture.path.exists())

    def test_failed_unmount_keeps_mount_and_directory_for_retry(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = FunctionFs(SimpleNamespace(directory=Path(temporary), function=Path("ffs.test")))
            fixture.path.mkdir()
            fixture.mounted = True
            with patch("usbip.functionfs.subprocess.run", side_effect=subprocess.CalledProcessError(1, "umount")):
                with self.assertRaises(AssertionError):
                    fixture.close()
            self.assertTrue(fixture.mounted)
            self.assertTrue(fixture.path.is_dir())
            with patch("usbip.functionfs.subprocess.run"):
                fixture.close()
            self.assertFalse(fixture.mounted)

    def test_readiness_failure_retains_owned_mount_when_cleanup_also_fails(self):
        with tempfile.TemporaryDirectory() as temporary:
            device = SimpleNamespace(directory=Path(temporary), function=Path("ffs.test"))
            device.userspace = FunctionFs(device)
            process = Mock(pid=1234, stdout=io.StringIO(""))
            process.poll.return_value = None
            with patch("usbip.functionfs.subprocess.Popen", return_value=process), \
                 patch("usbip.functionfs.select.select", return_value=([process.stdout], [], [])), \
                 patch("usbip.functionfs.subprocess.run", side_effect=[None, subprocess.CalledProcessError(1, "umount")]):
                with self.assertRaises(ValueError) as raised:
                    device.userspace.start()
            self.assertTrue(device.userspace.mounted)
            self.assertTrue(device.userspace.path.is_dir())
            self.assertIsNone(device.userspace.process)
            self.assertIn("FunctionFS setup cleanup", raised.exception.__notes__[0])
            with patch("usbip.functionfs.subprocess.run"):
                device.userspace.close()


if __name__ == "__main__":
    unittest.main()
