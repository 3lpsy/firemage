"""Real guest egress through TLS inspection and authenticated upstream CONNECT."""
import base64
import contextlib
import http.server
import os
import secrets
import select
import socket
import socketserver
import ssl
import subprocess
import threading

from .egress_unix import unix_egress
from .egress_recovery import recovery
from .egress_catalog import shared_catalog
from .egress_websocket import origin as websocket_origin, websocket_egress


class Origin(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        authorized = self.headers.get("Authorization") == "Bearer guest-proxy-test-secret"
        self.server.authorized.append(authorized)
        if self.headers.get("Upgrade", "").lower() == "websocket":
            websocket_origin(self, authorized)
            return
        if hasattr(self.server, "paths"):
            self.server.paths.append(self.path)
        body = b"egress-origin-ok\n" if authorized else b"missing-credential\n"
        if authorized and self.path == "/allowed/stage":
            body = (self.server.stage + "\n").encode()
        self.send_response(200 if authorized else 401)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        tracker = getattr(self.server, "catalog_tracker", None)
        name, prefix, received = None, b"", 0
        try:
            while data := self.request.recv(4096):
                received += len(data)
                if tracker and name is None:
                    prefix = (prefix + data)[:64]
                    first, separator, _ = prefix.partition(b"\n")
                    if separator and first in (b"held-one", b"held-two"):
                        name = first.decode()
                        tracker.started(name, received)
                elif tracker and name:
                    tracker.received(name, len(data))
                self.request.sendall(data)
        except (ConnectionError, OSError):
            pass
        finally:
            if tracker and name:
                tracker.closed(name)


class Upstream(http.server.BaseHTTPRequestHandler):
    def do_CONNECT(self):
        expected = "Basic " + base64.b64encode(b"proxy-user:proxy-test-password").decode()
        if self.headers.get("Proxy-Authorization") != expected or self.path not in self.server.targets:
            self.send_error(403)
            return
        host, port = self.path.rsplit(":", 1)
        with socket.create_connection((host, int(port)), timeout=5) as target:
            self.server.seen.append(self.path)
            self.send_response(200)
            self.end_headers()
            readers = [self.connection, target]
            while readers:
                ready, _, _ = select.select(readers, [], [], 20)
                if not ready:
                    return
                for source in ready:
                    data = source.recv(65536)
                    destination = target if source is self.connection else self.connection
                    if data:
                        destination.sendall(data)
                    else:
                        readers.remove(source)
                        with contextlib.suppress(OSError):
                            destination.shutdown(socket.SHUT_WR)

    def log_message(self, *_):
        pass


class Fixture:
    """Dummy interface with plain/TLS/echo origins, an authenticated upstream, both secrets
    and a firemage-only network; `low`/`span` pick a disjoint 198.18-198.19 address band."""

    def __init__(self, harness, network, prefix="fme", low=120, span=100):
        self.harness, self.network = harness, network
        self.suffix = secrets.randbelow(span) + low
        self.target, self.gateway = f"198.18.{self.suffix}.1", f"198.19.{self.suffix}.1"
        self.guest = f"198.19.{self.suffix}.2"
        self.interface = f"{prefix}{os.getpid():x}"
        self.servers, self.threads = [], []

    def __enter__(self):
        subprocess.run(["ip", "link", "add", self.interface, "type", "dummy"], check=True, timeout=10)
        try:
            self._start()
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def _start(self):
        harness, target = self.harness, self.target
        subprocess.run(["ip", "addr", "add", f"{target}/32", "dev", self.interface], check=True, timeout=10)
        subprocess.run(["ip", "link", "set", self.interface, "up"], check=True, timeout=10)
        self.plain = http.server.ThreadingHTTPServer((target, 0), Origin)
        self.tls = http.server.ThreadingHTTPServer((target, 0), Origin)
        self.echo = socketserver.ThreadingTCPServer((target, 0), Echo)
        self.echo.daemon_threads = True
        self.upstream = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Upstream)
        self.tls_upstream = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Upstream)
        self.tls_upstream.seen = []
        self.host_service = http.server.ThreadingHTTPServer(("0.0.0.0", 0), Origin)
        self.host_service.authorized = []
        self.plain.authorized, self.tls.authorized, self.upstream.seen = [], [], []
        self.plain.paths, self.tls.paths = [], []
        self.plain_port, self.tls_port, self.echo_port = [
            server.server_address[1] for server in (self.plain, self.tls, self.echo)]
        self.host_port = self.host_service.server_address[1]
        self.upstream.targets = {f"{target}:{port}" for port in (self.plain_port, self.tls_port, self.echo_port)}
        self.tls_upstream.targets = self.upstream.targets.copy()
        cert, key = harness.directory / f"{self.interface}-origin.pem", harness.directory / f"{self.interface}-origin.key"
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", f"/CN={target}", "-addext", f"subjectAltName=IP:{target}",
            "-addext", "basicConstraints=critical,CA:FALSE", "-addext",
            "keyUsage=critical,digitalSignature,keyEncipherment", "-addext",
            "extendedKeyUsage=serverAuth", "-keyout", str(key), "-out", str(cert),
        ], check=True, capture_output=True, timeout=30)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        self.tls.socket = context.wrap_socket(self.tls.socket, server_side=True)
        self.servers.extend((self.plain, self.tls, self.echo, self.upstream, self.tls_upstream, self.host_service))
        for server in self.servers:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            self.threads.append(thread)
        for name, value in (("egress-api-key", "guest-proxy-test-secret"),
                            ("egress-proxy-password", "proxy-test-password")):
            harness.request("PUT", f"/v1/secrets/{name}", {"value": value})
        harness.request("POST", "/v1/networks", {
            "name": self.network, "subnet": f"198.19.{self.suffix}.0/24", "gateway": self.gateway,
            "policy": {"mode": "firemage-only"},
        })
        harness.networks.append(self.network)
        rules = [{"connection": {"route": {"mode": "direct"}},
            "scheme": scheme, "host": target, "port": port, "methods": ["GET"],
            "path_prefix": "/allowed", "allowed_ips": [f"{target}/32"],
            "headers": {"Authorization": {"secret": "egress-api-key", "prefix": "Bearer "}},
        } for scheme, port in (("http", self.plain_port), ("https", self.tls_port))]
        self.policy = {
            "http": {"port": 3128, "rules": rules, "upstream_ca_pem": cert.read_text()},
            "tunnels": [{"connection": {"route": {"mode": "direct"}}, "name": "echo", "listen_port": 19090, "target_host": target,
                         "target_port": self.echo_port, "allowed_ips": [f"{target}/32"]}],
        }
        proxy_definition = {
            "url": f"http://127.0.0.1:{self.upstream.server_address[1]}", "dns": "server",
            "username": "proxy-user", "password": {"secret": "egress-proxy-password"}}
        self.proxy = harness.request("POST", "/v1/egress/proxies", {
            "alias": f"{self.interface}-plain", "proxy": proxy_definition})
        self.tls_proxy = harness.request("POST", "/v1/egress/proxies", {
            "alias": f"{self.interface}-tls", "proxy": {
                **proxy_definition, "url": f"http://127.0.0.1:{self.tls_upstream.server_address[1]}"}})
        for rule in self.policy["http"]["rules"] + self.policy["tunnels"]:
            rule["connection"] = {"route": {"mode": "proxy", "proxy": self.proxy["id"]}, "dns": "server"}
        self.policy["http"]["rules"][1]["connection"] = {
            "route": {"mode": "proxy", "proxy": self.tls_proxy["id"]}, "dns": "server"}


    def attachment(self, mac, host=2):
        """Guest attachment on the fixture network; `host` picks the address for a second VM."""
        return {"network": self.network, "address": f"198.19.{self.suffix}.{host}", "mac": mac}

    def __exit__(self, *_):
        for server in self.servers:
            server.shutdown()
            server.server_close()
        for thread in self.threads:
            thread.join(timeout=5)
        with contextlib.suppress(subprocess.SubprocessError):
            subprocess.run(["ip", "link", "delete", self.interface], check=True, timeout=10)


def isolated_egress(harness):
    with Fixture(harness, "firemage-only-acceptance") as fx:
        script = guest_script(fx.target, fx.gateway, fx.plain_port, fx.tls_port, harness.port, fx.host_port)
        vm = harness.define("firemage-only-egress", script, network=fx.attachment("02:fc:00:00:00:04"), egress=fx.policy)
        harness.action(vm, "start")
        harness.state(vm, "stopped", timeout=120)
        assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
        assert harness.output(vm, "result") == b"egress-policy-ok\n"
        assert fx.plain.authorized and all(fx.plain.authorized), "plain requests did not receive injected credentials"
        assert fx.tls.authorized and all(fx.tls.authorized), "TLS requests did not receive injected credentials"
        assert set(fx.upstream.seen) == {f"{fx.target}:{port}" for port in (fx.plain_port, fx.echo_port)}, "HTTP/TCP used the wrong upstream"
        assert set(fx.tls_upstream.seen) == {f"{fx.target}:{fx.tls_port}"}, "HTTPS did not use its separate upstream"
        print("PASS isolated egress: HTTP/TLS rules, credential injection, upstream auth, binary tunnel, host bypass blocked", flush=True)
        websocket_egress(harness, fx)
        shared_catalog(harness, fx.target, fx.gateway, fx.network, fx.policy, fx.plain, fx.upstream, fx.echo, fx.host_port)
        recovery(harness, fx.target, fx.gateway, fx.network, fx.policy, fx.plain, fx.tls, fx.host_port)
        unix_egress(harness, fx)


def guest_script(target, gateway, plain_port, tls_port, management_port, host_port):
    return f"""set -eu
command -v curl >/dev/null
[ -n "$http_proxy" ]
[ -f "$CURL_CA_BUNDLE" ]
curl -fsS --max-time 10 -H 'Authorization: attacker-value' http://{target}:{plain_port}/allowed > /firemage/output/http
curl -fsS --max-time 10 https://{target}:{tls_port}/allowed > /firemage/output/https
grep -qx 'egress-origin-ok' /firemage/output/http
grep -qx 'egress-origin-ok' /firemage/output/https
[ "$(curl -sS --max-time 10 -o /dev/null -w '%{{http_code}}' https://{target}:{tls_port}/denied)" = 403 ]
[ "$(curl -sS --max-time 10 -X POST -o /dev/null -w '%{{http_code}}' https://{target}:{tls_port}/allowed)" = 403 ]
if curl -fsS --max-time 3 --noproxy '*' http://{target}:{plain_port}/allowed; then exit 1; fi
if curl -sS --max-time 3 --noproxy '*' http://{gateway}:{host_port}/; then exit 1; fi
if curl -kfsS --max-time 3 --noproxy '*' https://{gateway}:{management_port}/health; then exit 1; fi
if curl -fsS --max-time 3 --noproxy '*' http://{gateway}:19091/; then exit 1; fi
printf '\\000\\377binary-tunnel\\001' > /firemage/output/tunnel-input
(timeout 3 nc {gateway} 19090 < /firemage/output/tunnel-input || true) > /firemage/output/tunnel-output
cmp /firemage/output/tunnel-input /firemage/output/tunnel-output
printf 'egress-policy-ok\\n' > /firemage/output/result
"""
