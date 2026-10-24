"""Exercise the controlled acceptance upstream without a guest or host network changes."""
from pathlib import Path
import socket
import sys
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm.socks_guest import address, exact, read_address
from vm.socks_upstream import close_controls, upstream


class UpstreamTests(unittest.TestCase):
    def test_authentication_phase_and_control_loss(self):
        with upstream() as proxy:
            proxy.password, proxy.phase = "fixture-password", "rotated"
            with socket.create_connection(proxy.server_address, timeout=3) as control:
                control.sendall(b"\x05\x01\x02")
                self.assertEqual(exact(control, 2), b"\x05\x02")
                control.sendall(b"\x01\x07fixture\x10fixture-password")
                self.assertEqual(exact(control, 2), b"\x01\x00")
                control.sendall(b"\x05\x03\x00" + address("0.0.0.0", 0))
                self.assertEqual(exact(control, 3), b"\x05\x00\x00")
                relay = read_address(control)
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as datagram:
                    datagram.settimeout(3)
                    packet = b"\0\0\0" + address("lifecycle.acceptance.invalid", 9999) + b"phase"
                    datagram.sendto(packet, relay)
                    reply, peer = datagram.recvfrom(65535)
                    self.assertEqual(peer, relay)
                    self.assertEqual(reply, b"\0\0\0" + address("203.0.113.5", 9999) + b"rotated")
                close_controls(proxy)
                self.assertEqual(control.recv(1), b"")
            deadline = time.monotonic() + 3
            while proxy.closed != 1 and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertEqual((proxy.opened, proxy.closed), (1, 1))
            proxy.available = False
            with socket.create_connection(proxy.server_address, timeout=3) as control:
                control.sendall(b"\x05\x01\x02")
                self.assertEqual(exact(control, 2), b"\x05\xff")

    def test_incorrect_password_never_opens_udp_relay(self):
        with upstream() as proxy:
            proxy.password = "correct"
            with socket.create_connection(proxy.server_address, timeout=3) as control:
                control.sendall(b"\x05\x01\x02")
                self.assertEqual(exact(control, 2), b"\x05\x02")
                control.sendall(b"\x01\x07fixture\x05wrong")
                self.assertEqual(exact(control, 2), b"\x01\x01")
            self.assertEqual(proxy.opened, 0)


if __name__ == "__main__":
    unittest.main()
