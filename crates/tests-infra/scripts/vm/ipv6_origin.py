"""Local-only IPv4/IPv6 origins for proxy, raw traffic and path-MTU acceptance."""
import base64
import hashlib
import http.server
import json
import signal
import socket
import socketserver
import ssl
import sys
import threading


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(15)
        while data := self.request.recv(65536):
            self.request.sendall(data)


class Bulk(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(30)
        digest, received = hashlib.sha256(), 0
        while data := self.request.recv(65536):
            digest.update(data)
            received += len(data)
            assert received <= 4 * 1024 * 1024
        self.request.sendall(digest.hexdigest().encode())


class Datagram(socketserver.BaseRequestHandler):
    def handle(self):
        payload, channel = self.request
        channel.sendto(payload, self.client_address)


class Http(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        allowed = self.headers.get("Authorization") == "Bearer ipv6-fixture-credential"
        if self.path.startswith("/allowed/websocket"):
            return self.websocket(allowed)
        body = b"ipv6-origin-ok" if allowed else b"raw-origin-ok"
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def websocket(self, allowed):
        if not allowed:
            self.send_error(403)
            return
        key = self.headers["Sec-WebSocket-Key"]
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        self.wfile.flush()
        self.connection.settimeout(60)
        while True:
            header = self.rfile.read(2)
            if len(header) != 2 or not header[1] & 128 or header[1] & 127 > 125:
                break
            mask, payload = self.rfile.read(4), self.rfile.read(header[1] & 127)
            if len(mask) != 4 or header[0] & 15 == 8:
                break
            data = bytes(value ^ mask[index % 4] for index, value in enumerate(payload))
            self.wfile.write(bytes([0x82, len(data)]) + data)
            self.wfile.flush()
        self.close_connection = True

    def log_message(self, *_):
        pass


def make(base, address, port, handler):
    class Server(base):
        address_family = socket.AF_INET6 if ":" in address else socket.AF_INET
        allow_reuse_address = True
        daemon_threads = True

        def server_bind(self):
            if self.address_family == socket.AF_INET6:
                self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
            super().server_bind()
    return Server((address, port), handler)


def main():
    addresses = json.loads(sys.argv[1])
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(sys.argv[2], sys.argv[3])
    servers = []
    for address in addresses:
        for port, handler in ((18022, Echo), (18023, Bulk), (18080, Http), (18443, Http)):
            base = http.server.ThreadingHTTPServer if handler is Http else socketserver.ThreadingTCPServer
            server = make(base, address, port, handler)
            if port == 18443:
                server.socket = context.wrap_socket(server.socket, server_side=True)
            servers.append(server)
        servers.append(make(socketserver.ThreadingUDPServer, address, 18053, Datagram))
    for server in servers:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    print("IPV6_ORIGINS_READY", flush=True)
    done = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: done.set())
    done.wait(1800)
    for server in servers:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
