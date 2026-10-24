"""Controlled UDP ASSOCIATE upstream with per-child observation and pinned relay replies."""
import contextlib
import select
import socket
import socketserver
import threading

from .socks_guest import address, exact, read_address


class Proxy(socketserver.BaseRequestHandler):
    def handle(self):
        control = self.request
        control.settimeout(10)
        version, count = exact(control, 2)
        methods = exact(control, count)
        assert version == 5
        if not self.server.available:
            control.sendall(b"\x05\xff")
            return
        if self.server.password is None:
            assert 0 in methods
            control.sendall(b"\x05\x00")
        else:
            assert 2 in methods
            control.sendall(b"\x05\x02")
            assert exact(control, 1) == b"\x01"
            user = exact(control, exact(control, 1)[0]).decode()
            password = exact(control, exact(control, 1)[0]).decode()
            accepted = user == "fixture" and password == self.server.password
            control.sendall(bytes([1, 0 if accepted else 1]))
            if not accepted:
                return
        assert exact(control, 3) == b"\x05\x03\x00"
        read_address(control)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as relay:
            relay.bind(("127.0.0.1", 0))
            control.sendall(b"\x05\x00\x00" + address(*relay.getsockname()))
            with self.server.lock:
                self.server.opened += 1
                self.server.controls.add(control)
            try:
                while True:
                    ready, _, _ = select.select([control, relay], [], [], 100)
                    if not ready or control in ready:
                        return
                    packet, peer = relay.recvfrom(65535)
                    assert packet[:4] == b"\0\0\0\x03", packet
                    length = packet[4]
                    host = packet[5:5 + length].decode()
                    assert host in ("one.acceptance.invalid", "two.acceptance.invalid", "lifecycle.acceptance.invalid"), host
                    with self.server.lock:
                        self.server.names.append(host)
                    # A proxy-resolved target returns a concrete source IP; the child keeps attribution.
                    payload = packet[7 + length:]
                    if host == "lifecycle.acceptance.invalid":
                        assert payload == b"phase"
                        payload = self.server.phase.encode()
                    relay.sendto(b"\0\0\0\x01\xcb\x00\x71\x05" + packet[5 + length:7 + length] + payload, peer)
            finally:
                with self.server.lock:
                    self.server.closed += 1
                    self.server.controls.discard(control)


@contextlib.contextmanager
def upstream():
    server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Proxy)
    server.daemon_threads = True
    server.lock = threading.Lock()
    server.opened = server.closed = 0
    server.names = []
    server.controls = set()
    server.password = None
    server.available = True
    server.phase = "initial"
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server
    finally:
        close_controls(server)
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def close_controls(server):
    with server.lock:
        controls = list(server.controls)
    for control in controls:
        with contextlib.suppress(OSError):
            control.shutdown(socket.SHUT_RDWR)
