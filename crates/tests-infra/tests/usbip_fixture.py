"""Check the synthetic peripheral's wire framing without claiming real VHCI acceptance."""
import json
from pathlib import Path
import socket
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from usbip.iso_peer import CONFIG, DEVICE, DEVID, Peer, exact
from usbip.usbfs_iso_peer import IsoPeer


def submit(sequence, direction, endpoint, length, setup=bytes(8), packets=0):
    return struct.pack(">10I", 1, sequence, DEVID, direction, endpoint, 0, length, 0, packets, 1) + setup


def response(connection, incoming=True):
    header = struct.unpack(">12I", exact(connection, 48))
    payload = exact(connection, header[6]) if incoming else b""
    iso = exact(connection, header[8] * 16)
    return header, payload, iso


class Peripheral(unittest.TestCase):
    def test_configured_layout_compact_iso_payload_errors_and_pending_unlink(self):
        kernel, guest = socket.socketpair()
        observe, observer = socket.socketpair()
        with guest, observer, Peer(kernel, observe) as peer:
            guest.settimeout(2)
            observer.settimeout(2)

            def observed(operation):
                observer.sendall(json.dumps({"op": operation}).encode() + b"\n")
                value = bytearray()
                while (byte := exact(observer, 1)) != b"\n":
                    value.extend(byte)
                return json.loads(value)

            initial = observed("initial")
            self.assertEqual(initial["descriptors"], list(DEVICE + CONFIG))
            self.assertEqual(initial["observed"], {"configuration": 0, "alternates": [], "endpoints": []})
            guest.sendall(submit(1, 1, 0, 64, struct.pack("<BBHHH", 0x80, 6, 0x100, 0, 64)))
            self.assertEqual(response(guest)[1], DEVICE)
            for sequence, kind, command in ((2, 0, 9), (3, 1, 11)):
                guest.sendall(submit(sequence, 0, 0, 0, struct.pack("<BBHHH", kind, command, 1, 0, 0)))
                self.assertEqual(response(guest, False)[0][5], 0)
            layout = observed("observe")
            self.assertEqual(layout["alternates"], [[0, 1]])
            self.assertEqual([item["address"] for item in layout["endpoints"]], [1, 129])
            packets = b"".join(struct.pack(">4I", offset, 64, 0, 0) for offset in (0, 64, 128, 192))
            guest.sendall(submit(4, 1, 1, 256, packets=4) + packets)
            header, payload, descriptors = response(guest)
            self.assertEqual((header[6], header[8], header[9]), (112, 4, 0))
            self.assertEqual(payload, b"\1" * 16 + b"\3" * 32 + b"\4" * 64)
            self.assertEqual(len(descriptors), 64)
            guest.sendall(submit(5, 0, 1, 256, packets=4) + bytes(range(256)) + packets)
            self.assertEqual(response(guest, False)[0][6], 256)
            guest.sendall(submit(6, 1, 1, 256, packets=4) + packets)
            header, _, descriptors = response(guest)
            self.assertEqual(header[9], 1)
            self.assertEqual(struct.unpack(">i", descriptors[28:32])[0], -18)
            guest.sendall(submit(7, 1, 1, 256, packets=4) + packets)
            guest.sendall(struct.pack(">12I", 2, 8, DEVID, 0, 0, 7, 0, 0, 0, 0, 0, 0))
            reply = struct.unpack(">12I", exact(guest, 48))
            self.assertEqual((reply[0], reply[1], reply[5]), (4, 8, (-104) & 0xFFFFFFFF))
            self.assertEqual(peer.counts, {"iso_in": 3, "iso_out": 1, "unlinks": 1, "layout_observations": 1})
            self.assertFalse(peer.pending)


class HostIsoPeripheral(unittest.TestCase):
    def test_native_packet_frames_sparse_output_errors_and_cancel(self):
        kernel, client = socket.socketpair()
        observed, unused = socket.socketpair()
        with client, unused, IsoPeer(kernel, observed) as peer:
            client.settimeout(2)
            for sequence, kind, command in ((1, 0, 9), (2, 1, 11)):
                client.sendall(submit(sequence, 0, 0, 0, struct.pack("<BBHHH", kind, command, 1, 0, 0)))
                self.assertEqual(response(client, False)[0][5], 0)
            packets = b"".join(struct.pack(">4I", index * 4, 4, 0, 0) for index in range(128))
            for sequence, mode, incoming in ((3, "in", True), (4, "out", False), (5, "error", True)):
                peer.select(mode)
                payload = b"" if incoming else b"".join(bytes(index % 251 for index in range(packet * 8, packet * 8 + 4))
                                                       for packet in range(128))
                client.sendall(submit(sequence, int(incoming), 1, 512, packets=128) + payload + packets)
                header, data, descriptors = response(client, incoming)
                self.assertEqual((header[6], header[8], header[9]), ((254 if mode == "error" else 256) if incoming else 512,
                                                                  128, int(mode == "error")))
                self.assertEqual(data, b"x" * header[6] if incoming else b"")
                self.assertEqual(len(descriptors), 128 * 16)
            peer.select("hold")
            client.sendall(submit(6, 1, 1, 512, packets=128) + packets)
            client.sendall(struct.pack(">12I", 2, 7, DEVID, 0, 0, 6, 0, 0, 0, 0, 0, 0))
            values = struct.unpack(">12I", exact(client, 48))
            self.assertEqual(values[:2], (4, 7))
            self.assertEqual(values[5], (-104) & 0xFFFFFFFF)
            self.assertFalse(peer.pending)


class IsoCleanup(unittest.TestCase):
    def test_unproven_worker_exit_keeps_import_transport_owned(self):
        from usbip.usbfs_iso_host import IsoHost
        host = IsoHost(import_only=True)
        owned, peer = socket.socketpair()
        host.stack.enter_context(owned)
        host.quiesced = False
        try:
            with self.assertRaisesRegex(AssertionError, "descendants remain"):
                host.__exit__(None, None, None)
            peer.sendall(b"still-owned")
            self.assertEqual(owned.recv(32), b"still-owned")
        finally:
            host.stack.close()
            peer.close()

    def test_launcher_holding_inherited_fd_is_reaped_before_empty_cgroup_proves_quiescence(self):
        import os
        import subprocess
        from types import SimpleNamespace
        from unittest.mock import patch
        from usbip.usbfs_iso_process import Pipeline
        reader, writer = os.pipe()
        process = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"],
                                   pass_fds=(writer,), stdout=subprocess.PIPE)
        os.close(writer)
        data, peer = socket.socketpair()
        host = SimpleNamespace(quiesced=False)
        fixture = Pipeline(None, None, host, data, "failure")
        fixture.processes.append(process)
        try:
            def empty_group(_group):
                self.assertIsNotNone(process.poll())
                self.assertEqual(os.read(reader, 1), b"")
            with patch("usbip.usbfs_iso_process.stop_group", side_effect=empty_group):
                fixture.__exit__(None, None, None)
            self.assertTrue(host.quiesced)
        finally:
            if process.poll() is None:
                process.kill()
            process.wait(timeout=5)
            os.close(reader)
            peer.close()

    def test_failed_launcher_reap_never_marks_host_quiesced(self):
        import subprocess
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from usbip.usbfs_iso_process import Pipeline
        data, peer = socket.socketpair()
        host = SimpleNamespace(quiesced=False)
        fixture = Pipeline(None, None, host, data, "failure")
        process = Mock()
        process.poll.return_value = None
        process.wait.side_effect = subprocess.TimeoutExpired("launcher", 10)
        fixture.processes.append(process)
        with peer, patch("usbip.usbfs_iso_process.stop_group"):
            with self.assertRaises(AssertionError):
                fixture.__exit__(None, None, None)
        self.assertFalse(host.quiesced)

    def test_failed_enumeration_closes_owned_transport_and_leaves_new_port_occupant(self):
        from types import SimpleNamespace
        from usbip.usbfs_iso_host import IsoHost
        owned, peer = socket.socketpair()
        host = IsoHost()
        host.peer = SimpleNamespace(data=owned)
        host.port = 0
        host.attached = True
        host.rows = lambda: {0: {"state": 6, "devid": DEVID + 1, "busid": "1-1"}}
        with owned, peer:
            with self.assertRaisesRegex(AssertionError, "different occupant"):
                host.__exit__(None, None, None)
            self.assertEqual(peer.recv(1), b"")


if __name__ == "__main__":
    unittest.main()
