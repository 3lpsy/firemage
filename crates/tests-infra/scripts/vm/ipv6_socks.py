"""Strict authenticated SOCKS5 fixture for both numeric destination families."""
import contextlib
import select
import socket
import socketserver
import struct


class Socks(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True
    scheme = "socks5"

    def __init__(self, address, fixture):
        self.address_family = socket.AF_INET6 if ":" in address else socket.AF_INET
        self.targets = {(host, port) for host in (fixture.host4, fixture.host6)
                        for port in (fixture.port, fixture.tls_port, fixture.echo_port)}
        self.targets.add((fixture.origin6, fixture.echo_port))
        self.seen = []
        super().__init__((address, 0), Handler)

    def server_bind(self):
        if self.address_family == socket.AF_INET6:
            self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        super().server_bind()


def read(channel, length):
    result = bytearray()
    while len(result) < length:
        part = channel.recv(length - len(result))
        if not part:
            raise EOFError("SOCKS fixture request ended early")
        result.extend(part)
    return bytes(result)


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(15)
        version, count = read(self.request, 2)
        assert version == 5 and 0 < count <= 8
        assert 2 in read(self.request, count), "SOCKS client omitted authentication"
        self.request.sendall(b"\x05\x02")
        version, length = read(self.request, 2)
        assert version == 1 and 0 < length <= 255
        username = read(self.request, length)
        length = read(self.request, 1)[0]
        password = read(self.request, length)
        assert (username, password) == (b"ipv6", b"proxy-secret"), "wrong SOCKS credentials"
        self.request.sendall(b"\x01\x00")
        version, command, reserved, kind = read(self.request, 4)
        assert (version, command, reserved) == (5, 1, 0)
        assert kind in (1, 4), "numeric SOCKS destination was encoded as a DNS name"
        family, length = (socket.AF_INET, 4) if kind == 1 else (socket.AF_INET6, 16)
        host = socket.inet_ntop(family, read(self.request, length))
        port = struct.unpack("!H", read(self.request, 2))[0]
        assert (host, port) in self.server.targets, "unexpected SOCKS fixture destination"
        self.server.seen.append((host, port))
        with socket.create_connection((host, port), timeout=5) as remote:
            self.request.sendall(b"\x05\x00\x00\x01\x7f\x00\x00\x01\x00\x00")
            remote.settimeout(15)
            readers = [self.request, remote]
            while readers:
                ready, _, _ = select.select(readers, [], [], 10)
                if not ready:
                    return
                for source in ready:
                    destination = remote if source is self.request else self.request
                    data = source.recv(65536)
                    if data:
                        destination.sendall(data)
                    else:
                        readers.remove(source)
                        with contextlib.suppress(OSError):
                            destination.shutdown(socket.SHUT_WR)
