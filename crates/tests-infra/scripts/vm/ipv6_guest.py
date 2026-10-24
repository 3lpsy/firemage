"""Bounded guest endpoints and network probes for IPv6 VM acceptance."""
import base64
import contextlib
import hashlib
import http.client
import http.server
import json
from pathlib import Path
import socket
import socketserver
import ssl
import threading
import time

from ipv6_inspect import inspect, metadata_route
from ipv6_packets import send_frames
from ipv6_guest_streams import streams

STOP = threading.Event()
TOKEN = str(time.monotonic_ns())
CONFIG = json.loads(Path("/firemage/input/ipv6-guest.json").read_text())
UDP = {}
UDP_PROBE = {"sent": 0, "error": None}
ICMP_OBSERVER = None


def probe(action):
    global ICMP_OBSERVER
    try:
        kind = action["kind"]
        if kind.startswith("stream-"):
            return streams(action)
        if kind == "identity":
            return {"ok": True, "token": TOKEN, "network": inspect()}
        if kind == "icmp-open":
            assert ICMP_OBSERVER is None
            ICMP_OBSERVER = socket.socket(socket.AF_INET6, socket.SOCK_RAW, socket.IPPROTO_ICMPV6)
            ICMP_OBSERVER.bind((CONFIG["address6"], 0))
            ICMP_OBSERVER.settimeout(1)
            return {"ok": True}
        if kind == "icmp-read":
            try:
                data, peer = ICMP_OBSERVER.recvfrom(65535)
                return {"ok": True, "source": peer[0], "data": base64.b64encode(data).decode()}
            except TimeoutError:
                return {"ok": True, "empty": True}
        if kind == "icmp-close":
            ICMP_OBSERVER.close()
            ICMP_OBSERVER = None
            return {"ok": True}
        if kind == "packets":
            return {"ok": True, "sent": send_frames(action["frames"])}
        if kind == "udp-peer":
            return {"ok": True, "peers": {key: value[1] for key, value in UDP.items()}}
        if kind == "udp-arm":
            server, peer = UDP[action["family"]]
            UDP_PROBE.update(sent=0, error=None, peer=list(peer))
            def transmit():
                for index in range(400):
                    try:
                        server.sendto(b"ipv6-stale-lease" if index % 2 else bytes(range(256)) * 255, peer)
                        UDP_PROBE["sent"] += 1
                    except OSError as error:
                        UDP_PROBE["error"] = str(error)
                    time.sleep(0.1)
            threading.Thread(target=transmit, daemon=True).start()
            return {"ok": True, "peer": list(peer)}
        if kind == "udp-probe":
            return {"ok": True, **UDP_PROBE}
        if kind == "udp-send":
            server, _ = UDP[action["family"]]
            payload = base64.b64decode(action["data"], validate=True)
            assert len(payload) <= 65507
            return {"ok": True, "sent": server.sendto(payload, (action["host"], action["port"]))}
        if kind == "finish":
            STOP.set()
            return {"ok": True}
        if kind == "proxy":
            return proxy(action)
        if kind == "metadata":
            metadata_route(CONFIG["address"])
            channel = http.client.HTTPConnection("169.254.169.254", 80, timeout=3)
            channel.request("PUT", "/latest/api/token", headers={"X-metadata-token-ttl-seconds": "60"})
            response = channel.getresponse()
            assert response.status == 200
            token = response.read().decode()
            channel.close()
            channel = http.client.HTTPConnection("169.254.169.254", 80, timeout=3)
            channel.request("GET", "/fixture", headers={"X-metadata-token": token})
            response = channel.getresponse()
            assert response.status == 200
            result = response.read().decode()
            channel.close()
            return {"ok": True, "value": result}
        host, port = action["host"], int(action["port"])
        assert 0 < port <= 65535
        with socket.create_connection((host, port), timeout=2) as channel:
            channel.settimeout(15)
            if kind == "bulk":
                payload = bytes(range(256)) * 4096
                channel.sendall(payload)
                channel.shutdown(socket.SHUT_WR)
                received = bytearray()
                while len(received) < 64:
                    part = channel.recv(64 - len(received))
                    assert part, "short bulk digest"
                    received.extend(part)
                assert received == hashlib.sha256(payload).hexdigest().encode(), received
                mtu = channel.getsockopt(socket.IPPROTO_IPV6, getattr(socket, "IPV6_MTU", 24))
                return {"ok": True, "bytes": len(payload), "mtu": mtu}
            assert kind == "tcp"
            payload = base64.b64decode(action.get("data", "aXB2Ni1wcm9iZQ=="), validate=True)
            assert len(payload) <= 65536
            channel.sendall(payload)
            received = bytearray()
            while len(received) < len(payload):
                data = channel.recv(len(payload) - len(received))
                assert data, "short TCP echo"
                received.extend(data)
            return {"ok": True, "data": base64.b64encode(received).decode()}
    except Exception as error:
        return {"ok": False, "error": f"{type(error).__name__}: {error}"}


def proxy(action):
    host, port = action["host"], int(action["port"])
    authority = f"[{host}]" if ":" in host else host
    proxy_host = action["gateway"]
    if action.get("tls"):
        context = ssl.create_default_context(cafile="/firemage/input/firemage/ca.pem")
        channel = http.client.HTTPSConnection(proxy_host, 3128, timeout=10, context=context)
        # Python's default CONNECT Host omits brackets around IPv6 literals.
        channel.set_tunnel(host, port, headers={"Host": f"{authority}:{port}"})
        target = action.get("path", "/allowed")
    else:
        channel = http.client.HTTPConnection(proxy_host, 3128, timeout=10)
        target = f"http://{authority}:{port}" + action.get("path", "/allowed")
    try:
        channel.request(action.get("method", "GET"), target, headers={"Authorization": "guest-credential"})
        response = channel.getresponse()
        data = response.read(4097)
        assert len(data) <= 4096
        return {"ok": True, "status": response.status, "data": base64.b64encode(data).decode()}
    finally:
        channel.close()


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(120)
        while not STOP.is_set():
            try:
                data = self.request.recv(65536)
                if not data:
                    return
                self.request.sendall(data)
            except OSError:
                return


class Http(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        if self.path == "/ws":
            return self.websocket()
        self.respond({"ok": True, "token": TOKEN, "family": "ipv6" if ":" in self.client_address[0] else "ipv4"})

    def websocket(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Connection", "Upgrade")
        self.send_header("Upgrade", "websocket")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        self.wfile.flush()
        self.connection.settimeout(30)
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

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        assert 0 < length <= 256 * 1024
        action = json.loads(self.rfile.read(length))
        self.respond(probe(action))

    def respond(self, result):
        data = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def udp(server):
    while not STOP.is_set():
        try:
            data, peer = server.recvfrom(65535)
            UDP["ipv6" if server.family == socket.AF_INET6 else "ipv4"] = (server, peer)
            server.sendto(data, peer)
        except TimeoutError:
            continue


def main():
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("/firemage/input/service-cert.pem", "/firemage/input/service-key.pem")
    with contextlib.ExitStack() as resources:
        servers, datagrams = [], []
        for address in [CONFIG.get("address"), CONFIG.get("address6")]:
            if not address:
                continue
            family = socket.AF_INET6 if ":" in address else socket.AF_INET
            server = resources.enter_context(socket.socket(family, socket.SOCK_DGRAM))
            if family == socket.AF_INET6:
                server.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                server.setsockopt(socket.IPPROTO_IPV6, getattr(socket, "IPV6_MTU_DISCOVER", 23), 0)
            server.bind((address, 10053))
            server.settimeout(1)
            datagrams.append(server)
            for port, handler in ((10022, Echo), (10080, Http), (10443, Http)):
                base = http.server.ThreadingHTTPServer if handler is Http else socketserver.ThreadingTCPServer
                class Server(base):
                    address_family = family
                    allow_reuse_address = True
                    daemon_threads = True

                    def server_bind(self):
                        if self.address_family == socket.AF_INET6:
                            self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                        super().server_bind()
                server = resources.enter_context(Server((address, port), handler))
                if port == 10443:
                    server.socket = context.wrap_socket(server.socket, server_side=True)
                servers.append(server)
        # Every enabled family binds UDP before either HTTP or the ready marker is published.
        for server in servers:
            threading.Thread(target=server.serve_forever, daemon=True).start()
        receivers = [threading.Thread(target=udp, args=(server,), daemon=True) for server in datagrams]
        for receiver in receivers:
            receiver.start()
        print("FIREMAGE_IPV6_READY " + TOKEN, flush=True)
        STOP.wait(1200)
        STOP.set()
        for receiver in receivers:
            receiver.join(timeout=2)
        for server in servers:
            server.shutdown()


if __name__ == "__main__":
    main()
