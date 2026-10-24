"""CoreDevice packet relay to a test-owned host TUN and IPv6 TCP echo peer."""
import contextlib
import fcntl
import json
import os
import secrets
import select
import socket
import struct
import subprocess
import threading
import time

from .hardware_usbmux import receive


class CoreDevice:
    def __init__(self):
        self.lock = threading.Lock()
        self.connections, self.descriptors = set(), set()
        self.handshakes = self.packets_up = self.packets_down = 0
        self.sequence = 0
        self.prefix = f"fd7e:{secrets.randbelow(65535) + 1:x}:{secrets.randbelow(65535) + 1:x}"

    def serve(self, connection, udid):
        header = receive(connection, 10)
        assert header[:9] == b"CDTunnel\0"
        request = json.loads(receive(connection, header[9]))
        assert request["type"] == "clientHandshakeRequest" and request["mtu"] == 1280
        with self.lock:
            self.sequence += 1
            index = self.sequence
        interface = f"fmcd{os.getpid():x}{index:x}"[:15]
        server, client = f"{self.prefix}:{index:x}::1", f"{self.prefix}:{index:x}::2"
        descriptor = os.open("/dev/net/tun", os.O_RDWR | os.O_CLOEXEC)
        echo = socket.socket(socket.AF_INET6, socket.SOCK_STREAM)
        try:
            fcntl.ioctl(descriptor, 0x400454CA, struct.pack("16sH", interface.encode(), 0x1001))
            subprocess.run(["ip", "-6", "addr", "add", f"{server}/64", "dev", interface, "nodad"], check=True, capture_output=True, timeout=10)
            subprocess.run(["ip", "link", "set", interface, "mtu", "1280", "up"], check=True, capture_output=True, timeout=10)
            echo.bind((server, 0))
            echo.listen(8)
            echo.settimeout(0.5)
            stop = threading.Event()
            thread = threading.Thread(target=self._echo, args=(echo, stop), daemon=True)
            thread.start()
            body = json.dumps({"ServerAddress": server, "ServerRSDPort": echo.getsockname()[1],
                               "ClientParameters": {"Address": client, "Netmask": "ffff:ffff:ffff:ffff::", "Mtu": 1280}},
                              separators=(",", ":")).encode()
            assert len(body) < 256
            connection.sendall(b"CDTunnel\0" + bytes([len(body)]) + body)
            with self.lock:
                self.connections.add(connection)
                self.descriptors.add(descriptor)
                self.handshakes += 1
            while True:
                ready, _, _ = select.select([connection, descriptor], [], [], 30)
                if connection in ready:
                    packet = receive(connection, 40)
                    assert packet[0] >> 4 == 6
                    packet += receive(connection, int.from_bytes(packet[4:6], "big"))
                    os.write(descriptor, packet)
                    with self.lock:
                        self.packets_up += 1
                if descriptor in ready:
                    packet = os.read(descriptor, 65536)
                    connection.sendall(packet)
                    with self.lock:
                        self.packets_down += 1
        finally:
            if "stop" in locals():
                stop.set()
            echo.close()
            with self.lock:
                self.connections.discard(connection)
                self.descriptors.discard(descriptor)
            os.close(descriptor)

    @staticmethod
    def _echo(listener, stop):
        def stream(connection):
            with connection:
                try:
                    while payload := connection.recv(65536):
                        connection.sendall(payload)
                except OSError:
                    pass
        while not stop.is_set():
            try:
                connection, _ = listener.accept()
                threading.Thread(target=stream, args=(connection,), daemon=True).start()
            except TimeoutError:
                pass
            except OSError:
                return

    def close(self):
        with self.lock:
            for connection in self.connections:
                with contextlib.suppress(OSError):
                    connection.shutdown(socket.SHUT_RDWR)
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            with self.lock:
                if not self.descriptors:
                    return
            time.sleep(0.05)
        raise AssertionError("CoreDevice fixture retained a TUN descriptor")
