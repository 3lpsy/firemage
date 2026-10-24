"""Bounded guest endpoints for real inbound service acceptance. Standard library only."""
import base64
import contextlib
import hashlib
import http.server
import json
import os
import socket
import socketserver
import ssl
import struct
import sys
import threading
import time

TCP, UDP, HTTP, HTTPS = 10022, 10053, 10080, 10443
STOP = threading.Event()
TOKEN = os.urandom(12).hex()
GATEWAY, HOST_PORT, PEER = sys.argv[1], int(sys.argv[2]), sys.argv[3]
UDP_SERVER = None
UDP_PEER = None
UDP_PROBE = {"sent": 0, "error": None}
UDP_PROBE_STOP = threading.Event()


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        # Match Services idle expiry while other routes undergo TLS and isolation checks.
        self.request.settimeout(300)
        while not STOP.is_set():
            try:
                data = self.request.recv(4096)
                if not data:
                    return
                self.request.sendall(data)
            except OSError:
                return


class EchoServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    allow_reuse_port = True
    daemon_threads = True


def denied(address, port, source=None):
    with socket.socket() as probe:
        probe.settimeout(2)
        if source is not None:
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
            probe.bind(("0.0.0.0", source))
        try:
            probe.connect((address, port))
            probe.sendall(b"GET /host HTTP/1.0\r\n\r\n")
            return False
        except (TimeoutError, ConnectionError, OSError):
            return True


class Http(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        if self.path == "/ws":
            return self.websocket()
        if self.path == "/udp-arm":
            assert UDP_SERVER is not None and UDP_PEER is not None
            peer = UDP_PEER
            UDP_PROBE.update({"sent": 0, "error": None, "peer": list(peer)})
            UDP_PROBE_STOP.clear()
            threading.Thread(target=udp_probe, args=(peer,), daemon=True).start()
            body = json.dumps(UDP_PROBE).encode()
        elif self.path.startswith("/udp-wrong-port/"):
            port = int(self.path.rsplit("/", 1)[1])
            assert 0 < port <= 65535 and UDP_SERVER is not None and UDP_PEER is not None
            payload = bytes(range(256)) * 255 + bytes(range(227))
            for _ in range(3):
                assert UDP_SERVER.sendto(payload, (GATEWAY, port)) == 65507
            body = json.dumps({"sent": 3}).encode()
        elif self.path == "/udp-probe-status":
            UDP_PROBE_STOP.set()
            body = json.dumps(UDP_PROBE).encode()
        elif self.path == "/probe":
            body = json.dumps({"host": denied(GATEWAY, HOST_PORT, 10024),
                               "lateral": denied(PEER, HTTP)}).encode()
        else:
            body = TOKEN.encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.wfile.flush()
        self.close_connection = True
        if self.path == "/finish":
            STOP.set()

    def websocket(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1(
            (key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Connection", "Upgrade")
        self.send_header("Upgrade", "websocket")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        self.wfile.flush()
        self.connection.settimeout(120)
        while not STOP.is_set():
            header = self.rfile.read(2)
            if len(header) != 2 or not header[1] & 128 or header[1] & 127 > 125:
                break
            mask = self.rfile.read(4)
            data = self.rfile.read(header[1] & 127)
            if len(mask) != 4 or header[0] & 15 == 8:
                break
            payload = bytes(value ^ mask[index % 4] for index, value in enumerate(data))
            self.wfile.write(bytes([0x82, len(payload)]) + payload)
            self.wfile.flush()
        self.close_connection = True

    def log_message(self, *_):
        pass


def udp_probe(peer):
    if UDP_PROBE_STOP.wait(2):
        return
    deadline = time.monotonic() + 40
    while not STOP.is_set() and not UDP_PROBE_STOP.is_set() and time.monotonic() < deadline:
        try:
            UDP_SERVER.sendto(b"FIREMAGE_HOST_ESCAPE_PROBE", peer)
            UDP_PROBE["sent"] += 1
        except OSError as error:
            UDP_PROBE["error"] = str(error)
            return
        UDP_PROBE_STOP.wait(0.05)


def udp(server):
    global UDP_PEER
    while not STOP.is_set():
        try:
            payload, peer = server.recvfrom(65535)
            UDP_PEER = peer
            server.sendto(payload, peer)
        except TimeoutError:
            continue


def main():
    global UDP_SERVER
    with contextlib.ExitStack() as resources:
        # HTTP readiness also requires UDP to be bound before any endpoint starts serving.
        UDP_SERVER = resources.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
        UDP_SERVER.bind(("0.0.0.0", UDP))
        UDP_SERVER.settimeout(1)
        servers = []
        for port, handler in ((TCP, Echo), (HTTP, Http), (HTTPS, Http), (10024, Echo)):
            kind = EchoServer if handler is Echo else http.server.ThreadingHTTPServer
            server = resources.enter_context(kind(("0.0.0.0", port), handler))
            servers.append(server)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain("/firemage/input/service-cert.pem", "/firemage/input/service-key.pem")
        servers[2].socket = context.wrap_socket(servers[2].socket, server_side=True)
        for server in servers:
            server.daemon_threads = True
            threading.Thread(target=server.serve_forever, daemon=True).start()
        receiver = threading.Thread(target=udp, args=(UDP_SERVER,), daemon=True)
        receiver.start()
        print("FIREMAGE_SERVICES_READY " + TOKEN, flush=True)
        STOP.wait(600)
        STOP.set()
        receiver.join(timeout=2)
        with open("/firemage/output/result", "w") as output:
            output.write(TOKEN + "\n")
        for server in servers:
            server.shutdown()


if __name__ == "__main__":
    main()
