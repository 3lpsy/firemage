"""Family-aware service clients and guest-control fixture setup."""
import base64
import http.client
import json
from pathlib import Path
import socket
import ssl

from .harness import wait_for
from .logs import preserve as preserve_logs
from .service_maps_model import definition, route


def endpoint(host, port, ca=None):
    channel = socket.create_connection((host, port), timeout=5)
    if ca:
        context = ssl.create_default_context(cafile=ca)
        channel = context.wrap_socket(channel, server_hostname="app.example.test")
    channel.settimeout(15)
    return channel


def request(host, port, action=None, path="/", ca=None):
    data = b"" if action is None else json.dumps(action).encode()
    method = "GET" if action is None else "POST"
    with endpoint(host, port, ca) as channel:
        channel.sendall((f"{method} {path} HTTP/1.1\r\nHost: app.example.test\r\n"
                         f"Content-Length: {len(data)}\r\nConnection: close\r\n\r\n").encode() + data)
        response = http.client.HTTPResponse(channel)
        response.begin()
        payload = response.read(1024 * 1024 + 1)
        assert len(payload) <= 1024 * 1024
        assert response.status == 200, (response.status, payload)
        return json.loads(payload)


def echo(host, port, payload=b"ipv6-service\0\xff"):
    channel = endpoint(host, port)
    channel.sendall(payload)
    received = bytearray()
    while len(received) < len(payload):
        data = channel.recv(len(payload) - len(received))
        assert data, "service stream ended early"
        received.extend(data)
    assert received == payload
    return channel


def datagram(host, port, payload):
    family = socket.AF_INET6 if ":" in host else socket.AF_INET
    channel = socket.socket(family, socket.SOCK_DGRAM)
    channel.settimeout(10)
    channel.connect((host, port))
    channel.send(payload)
    assert channel.recv(65535) == payload
    return channel


def guest_files(fixture, attachment):
    files = [{"path": name, "content": Path(__file__).with_name(name).read_text()}
             for name in ("ipv6_guest.py", "ipv6_guest_streams.py", "ipv6_packets.py", "ipv6_inspect.py")]
    files.extend([{"path": "ipv6-guest.json", "content": json.dumps(attachment)},
                  {"path": "service-cert.pem", "content": fixture.cert["cert"].read_text()},
                  {"path": "service-key.pem", "content": fixture.cert["key"].read_text()}])
    script = ("set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
              "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
              "export PYTHONPATH=/firemage/input:/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
              "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
              "/opt/service-python/python3 /firemage/input/ipv6_guest.py\n")
    return [{"path": "run.sh", "content": script}] + files


class Guest:
    def __init__(self, harness, fixture, name, dual=False, ipv4_only=False):
        self.harness, self.fixture = harness, fixture
        self.network = fixture.network(name, dual, mode="firemage-only", ipv4_only=ipv4_only)
        self.attachment = harness.request("GET", f"/v1/networks/{name}/suggestion")
        self.maps = []
        self.map_sequence = 0
        extra = {"metadata": {"fixture": "initial"}} if dual else {}
        self.vm = harness.define(name, "", kind="persistent", memory_mib=256,
                                 rootfs={"kind": "local", "path": str(fixture.disk)},
                                 network=self.attachment, egress=fixture.policy(),
                                 files=guest_files(fixture, self.attachment), **extra)
        self.control = self.add("tcp", 10080, "ipv4" if ipv4_only else "ipv6")

    def add(self, mode, port, guest_family="ipv6", host="127.0.0.1", tls=False, **kwargs):
        item = route(port=port, **kwargs)
        item["guest_family"] = guest_family
        self.map_sequence += 1
        value = definition(f"v6-{self.vm[:8]}-{self.map_sequence}", mode, [item], tls=tls)
        value["listener"]["bind"]["address"] = host
        if host == "::1":
            with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM if mode == "udp" else socket.SOCK_STREAM) as reservation:
                reservation.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                reservation.bind((host, 0))
                value["listener"]["bind"]["port"] = reservation.getsockname()[1]
        row = self.harness.request("POST", "/v1/service-maps", {"definition": value,
            "bindings": [{"route_id": item["id"], "vm_id": self.vm}]})
        self.maps.append(row["id"])
        assert row["status"]["state"] not in ("error", "degraded"), row
        return {"host": host, "port": value["listener"]["bind"]["port"], "id": row["id"]}

    def start(self):
        try:
            self.harness.action(self.vm, "start")
            wait_for("IPv6 guest bootstrap", lambda: "FIREMAGE_IPV6_READY" in self.harness.console(self.vm))
            wait_for("IPv6 service control", self.ready)
        except BaseException:
            preserve_logs(self.harness.data, self.harness.results)
            raise

    def ready(self):
        try:
            return self.call({"kind": "identity"})
        except (OSError, AssertionError, http.client.HTTPException):
            return None

    def call(self, action):
        return request(self.control["host"], self.control["port"], action)

    def policy(self, value):
        if value["mode"] != "firemage-only":
            current = self.harness.request("GET", f"/v1/vms/{self.vm}")["spec"]
            if current.get("egress") is not None or bool(current.get("egress_policies")):
                self.harness.request("PUT", f"/v1/vms/{self.vm}/egress-policy", {"policy_id": None})
        self.network["policy"] = value
        self.harness.request("PUT", f"/v1/networks/{self.network['name']}", self.network)

    def remove(self, identifier):
        row = self.harness.request("GET", f"/v1/service-maps/{identifier}")
        row["definition"]["enabled"] = False
        row = self.harness.request("PUT", f"/v1/service-maps/{identifier}", {
            "revision": row["revision"], "definition": row["definition"], "bindings": []})
        self.harness.request("DELETE", f"/v1/service-maps/{identifier}?revision={row['revision']}")
        self.maps.remove(identifier)

    def close(self):
        for identifier in list(self.maps):
            self.remove(identifier)
        self.harness.action(self.vm, "stop")
        self.harness.request("DELETE", f"/v1/vms/{self.vm}")
        self.harness.request("DELETE", f"/v1/networks/{self.network['name']}")


def decoded(result):
    assert result["ok"], result
    return base64.b64decode(result["data"], validate=True)
