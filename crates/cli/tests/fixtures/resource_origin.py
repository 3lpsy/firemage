"""Disposable HTTPS resources, OCI registry and a recording CONNECT proxy."""

import hashlib
import http.server
import io
import json
import os
import platform
import select
import socket
import socketserver
import ssl
import subprocess
import tarfile
import threading


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def servers(root):
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
        "-keyout", str(root / "origin.key"), "-out", str(root / "origin.pem"),
        "-days", "1", "-subj", "/CN=resource fixture",
        "-addext", "subjectAltName=IP:127.0.0.1",
        "-addext", "basicConstraints=critical,CA:FALSE",
    ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    layer = io.BytesIO()
    with tarfile.open(fileobj=layer, mode="w") as archive:
        for path, body in [("bin/sh", b"#!/bin/sh\n"), ("etc/marker", b"routed image")]:
            entry = tarfile.TarInfo(path)
            entry.size, entry.mode = len(body), 0o755
            entry.uid, entry.gid = os.geteuid(), os.getegid()
            archive.addfile(entry, io.BytesIO(body))
    layer = layer.getvalue()
    config = json.dumps({"architecture": {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()],
        "os": "linux", "rootfs": {"type": "layers", "diff_ids": [digest(layer)]},
        "config": {"Cmd": ["/bin/sh"]}}).encode()
    manifest = json.dumps({"schemaVersion": 2,
        "config": {"mediaType": "application/vnd.oci.image.config.v1+json", "size": len(config), "digest": digest(config)},
        "layers": [{"mediaType": "application/vnd.oci.image.layer.v1.tar", "size": len(layer), "digest": digest(layer)}]}).encode()
    blobs = {digest(data): data for data in [manifest, config, layer]}
    state = {"requests": [], "connects": [], "denied": False}

    class Origin(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            state["requests"].append((self.command, self.path))
            if self.path.startswith("/v2/private/") and self.headers.get("Authorization") != "Basic cm9ib3Q6c2VjcmV0":
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="registry"')
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if self.path.startswith("/v2/"):
                suffix = self.path.rsplit("/", 1)[-1]
                body = manifest if suffix == "latest" else blobs[suffix]
            else:
                body = ("resource:" + self.path).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Docker-Content-Digest", digest(body))
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)

    origin = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Origin)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "origin.pem", root / "origin.key")
    origin.socket = context.wrap_socket(origin.socket, server_side=True)

    class Tunnel(socketserver.StreamRequestHandler):
        def handle(self):
            line = self.rfile.readline().decode()
            if not line:
                return
            method, target, _ = line.split()
            assert method == "CONNECT"
            while self.rfile.readline().strip():
                pass
            state["connects"].append(target)
            if state["denied"]:
                self.wfile.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                return
            assert target == f"127.0.0.1:{origin.server_port}", target
            with socket.create_connection(("127.0.0.1", origin.server_port)) as remote:
                self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\n")
                self.wfile.flush()
                while True:
                    readers, _, _ = select.select([self.connection, remote], [], [], 20)
                    if not readers:
                        return
                    for source in readers:
                        data = source.recv(65536)
                        if not data:
                            return
                        (remote if source is self.connection else self.connection).sendall(data)

    class Proxy(socketserver.ThreadingTCPServer):
        daemon_threads = True

    proxy = Proxy(("127.0.0.1", 0), Tunnel)
    for server in [origin, proxy]:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    return origin, proxy, state
