"""Crossed host/guest address families for every published service transport."""
import base64
import os
from pathlib import Path
import signal
import socket

from .harness import wait_for
from .ipv6_clients import datagram, echo, endpoint, request
from .service_maps_clients import _echo_frame, _frame, ensure_closed
from .service_maps_model import tls_backend


def websocket(host, port, ca=None):
    channel = endpoint(host, port, ca)
    payload = b"ipv6-websocket"
    channel.sendall(("GET /ws HTTP/1.1\r\nHost: app.example.test\r\nConnection: Upgrade\r\n"
                     "Upgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
                     "Sec-WebSocket-Version: 13\r\n\r\n").encode() + _frame(payload))
    received = b""
    while b"\r\n\r\n" not in received:
        part = channel.recv(4096)
        assert part and len(received) < 32768
        received += part
    headers, buffered = received.split(b"\r\n\r\n", 1)
    assert headers.startswith(b"HTTP/1.1 101"), headers
    _echo_frame(channel, payload, buffered)
    return channel


def services(guest):
    guest.policy({"mode": "isolated"})
    token = guest.call({"kind": "identity"})["token"]
    families = ["ipv6"] + (["ipv4"] if guest.attachment.get("address") else [])
    for family in families:
        for host in ("127.0.0.1", "::1"):
            tcp = guest.add("tcp", 10022, family, host)
            channel = echo(host, tcp["port"])
            guest.remove(tcp["id"])
            ensure_closed(channel)
            udp = guest.add("udp", 10053, family, host)
            for payload in (b"", b"datagram\0\xff", bytes(range(256)) * 64, bytes(range(256)) * 255 + bytes(range(227))):
                datagram(host, udp["port"], payload).close()
            _ungranted_port(guest, family)
            lease = datagram(host, udp["port"], b"lease-before-revoke")
            guest.remove(udp["id"])
            lease.settimeout(1)
            lease.send(b"revoked")
            try:
                lease.recv(65535)
                raise AssertionError("revoked IPv6 UDP service remained usable")
            except (TimeoutError, ConnectionRefusedError):
                pass
            finally:
                lease.close()
            for mode, tls, backend in (
                ("http", False, None), ("http", True, None),
                ("tls-passthrough", False, None),
                ("tls-stream", True, tls_backend({"mode": "ca", "certificate": {"secret": "service-ca"}})),
            ):
                guest_port = 10443 if mode in ("tls-passthrough", "tls-stream") else 10080
                item = guest.add(mode, guest_port, family, host, tls=tls, hostnames=["app.example.test"],
                                 backend=backend, websocket=mode == "http")
                ca = guest.fixture.cert["ca"] if tls or mode == "tls-passthrough" else None
                response = request(host, item["port"], ca=ca)
                assert response["token"] == token and response["family"] == family, response
                if mode == "http":
                    upgraded = websocket(host, item["port"], ca)
                    guest.remove(item["id"])
                    ensure_closed(upgraded)
                else:
                    guest.remove(item["id"])
    _worker_crash(guest)
    print(f"PASS IPv6 services {guest.vm}: crossed TCP/UDP/HTTP/TLS/WebSocket, empty/fragmented UDP, live revoke and worker crash", flush=True)


def _worker_pids(guest):
    pids = set()
    for path in guest.harness.service_cgroup.glob("firemage-service-*/cgroup.procs"):
        try:
            for pid in path.read_text().split():
                if (Path("/proc") / pid / "cmdline").read_bytes().split(b"\0")[0] == b"/worker":
                    pids.add(int(pid))
        except FileNotFoundError:
            pass
    return pids


def _worker_crash(guest):
    before = _worker_pids(guest)
    item = guest.add("udp", 10053, "ipv6", "::1")
    try:
        workers = _worker_pids(guest) - before
        assert len(workers) == 1, workers
        with datagram(item["host"], item["port"], b"before-worker-crash") as channel:
            os.kill(workers.pop(), signal.SIGKILL)
            wait_for("IPv6 service worker failure", lambda: guest.harness.request(
                "GET", f"/v1/service-maps/{item['id']}")["status"]["state"] in ("error", "degraded"))
            channel.settimeout(1)
            channel.send(b"revoked-worker")
            try:
                channel.recv(65535)
                raise AssertionError("dead worker's IPv6 UDP service remained active")
            except (TimeoutError, ConnectionRefusedError):
                pass
        row = guest.harness.request("GET", f"/v1/service-maps/{item['id']}")
        guest.harness.request("PUT", f"/v1/service-maps/{item['id']}", {
            "revision": row["revision"], "definition": row["definition"]})
        datagram(item["host"], item["port"], b"after-worker-repair").close()
    finally:
        guest.remove(item["id"])


def _ungranted_port(guest, family):
    address = guest.fixture.gateway6 if family == "ipv6" else guest.fixture.gateway4
    with socket.socket(socket.AF_INET6 if family == "ipv6" else socket.AF_INET, socket.SOCK_DGRAM) as receiver:
        receiver.bind((address, 0))
        receiver.settimeout(1)
        result = guest.call({"kind": "udp-send", "family": family, "host": address,
                             "port": receiver.getsockname()[1],
                             "data": base64.b64encode(bytes(range(256)) * 255).decode()})
        assert result["ok"] and result["sent"] == 65280, result
        try:
            data = receiver.recv(65535)
            raise AssertionError(f"fragmented service traffic reached ungranted host socket: {len(data)} bytes")
        except TimeoutError:
            pass
