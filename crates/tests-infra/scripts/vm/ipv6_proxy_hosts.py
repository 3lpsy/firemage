"""Bounded local DNS, CONNECT and Unix origins used by the IPv6 acceptance cases."""
import contextlib
import http.server
import os
import select
import socket
import socketserver
import ssl
import struct
import threading


class Dns(socketserver.ThreadingUDPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, fixture):
        self.records = {"v6-only.test": [fixture.host6], "v4-only.test": [fixture.host4],
                        "mixed.test": [fixture.host6, fixture.host4],
                        "fallback.test": [fixture.host4, fixture.host6],
                        "filtered.test": [fixture.host4, fixture.origin6]}
        self.queries = []
        super().__init__(("127.0.0.1", 53), DnsHandler)


class DnsHandler(socketserver.BaseRequestHandler):
    def handle(self):
        data, channel = self.request
        if len(data) < 17 or len(data) > 512 or data[4:6] != b"\0\1":
            return
        index, labels = 12, []
        while index < len(data) and data[index]:
            length = data[index]
            if length > 63 or index + length + 1 >= len(data):
                return
            labels.append(data[index + 1:index + length + 1].decode("ascii"))
            index += length + 1
        if index + 5 > len(data):
            return
        name = ".".join(labels).lower()
        kind, cls = struct.unpack_from("!HH", data, index + 1)
        if cls != 1:
            return
        self.server.queries.append((name, kind))
        records = self.server.records.get(name, [])
        values = [socket.inet_pton(socket.AF_INET6 if ":" in address else socket.AF_INET, address)
                  for address in records if kind == (28 if ":" in address else 1)]
        answer = b"".join(b"\xc0\x0c" + struct.pack("!HHIH", kind, 1, 0, len(value)) + value for value in values)
        response = data[:2] + struct.pack("!5H", 0x8180 if name in self.server.records else 0x8183, 1, len(values), 0, 0)
        channel.sendto(response + data[12:index + 5] + answer, self.client_address)


class Upstream(http.server.ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, fixture, tls=False):
        self.scheme = "https" if tls else "http"
        self.address_family = socket.AF_INET6 if ":" in address else socket.AF_INET
        self.targets = {(host, port) for host in (fixture.host4, fixture.host6)
                        for port in (fixture.port, fixture.tls_port, fixture.echo_port)}
        self.seen = []
        super().__init__((address, 0), Connect)
        if tls:
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(fixture.origin_cert, fixture.origin_key)
            self.socket = context.wrap_socket(self.socket, server_side=True)

    def server_bind(self):
        if self.address_family == socket.AF_INET6:
            self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        super().server_bind()


class Connect(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_CONNECT(self):
        host, separator, port = self.path.rpartition(":")
        host = host.removeprefix("[").removesuffix("]")
        if not separator or not port.isdigit() or (host, int(port)) not in self.server.targets:
            self.send_error(403)
            return
        if self.headers.get("Proxy-Authorization") != "Basic aXB2Njpwcm94eS1zZWNyZXQ=":
            self.send_error(407)
            return
        self.server.seen.append((host, int(port)))
        with socket.create_connection((host, int(port)), timeout=5) as remote:
            self.send_response(200)
            self.end_headers()
            self.wfile.flush()
            self.connection.settimeout(15)
            remote.settimeout(15)
            readers = [self.connection, remote]
            while readers:
                ready, _, _ = select.select(readers, [], [], 10)
                if not ready:
                    return
                for source in ready:
                    destination = remote if source is self.connection else self.connection
                    data = source.recv(65536)
                    if data:
                        destination.sendall(data)
                    else:
                        readers.remove(source)
                        with contextlib.suppress(OSError):
                            destination.shutdown(socket.SHUT_WR)
        self.close_connection = True

    def log_message(self, *_):
        pass


class Unix(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True

    def __init__(self, path):
        self.opened, self.closed = 0, 0
        super().__init__(str(path), UnixEcho)
        os.chmod(path, 0o666)


class UnixEcho(socketserver.BaseRequestHandler):
    def handle(self):
        peer = struct.unpack("3i", self.request.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        groups = self.request.getsockopt(socket.SOL_SOCKET, getattr(socket, "SO_PEERGROUPS", 59), 256)
        assert peer[1:] == (65534, 65534) and groups == b"", (peer, groups)
        self.server.opened += 1
        self.request.settimeout(30)
        try:
            while payload := self.request.recv(65536):
                self.request.sendall(payload)
        finally:
            self.server.closed += 1


class Running:
    def __init__(self, server):
        self.server = server

    def __enter__(self):
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        return self.server

    def __exit__(self, *_):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)
        assert not self.thread.is_alive(), "IPv6 fixture server thread leaked"
