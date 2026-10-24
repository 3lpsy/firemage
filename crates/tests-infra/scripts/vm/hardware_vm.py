"""Owner-scoped real guests with a service-map control endpoint."""
import contextlib
import http.client
import json
from pathlib import Path
import uuid

from .harness import wait_for
from .service_maps_model import definition, route


class Guest:
    def __init__(self, fixture, name, index, families, token, web_terminal=None):
        self.fixture, self.harness, self.token = fixture, fixture.harness, token
        self.vm = self.network = self.service = None
        self.name = name
        fixture.guests.append(self)
        self.prefix = f"fd79:{index:x}"
        with self.owner():
            net = {"name": name, "policy": {"mode": "isolated"}}
            if families != "ipv6":
                net.update(subnet=f"198.19.{index}.0/24", gateway=f"198.19.{index}.1")
            if families != "ipv4":
                net.update(subnet6=f"{self.prefix}::/64", gateway6=f"{self.prefix}::1")
            self.network = self.harness.request("POST", "/v1/networks", net)
            self.harness.networks.append(self.network["name"])
            self.attachment = self.harness.request("GET", f"/v1/networks/{name}/suggestion")
            script = ("set -eu\nexport PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
                      "export PYTHONPATH=/firemage/input:/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
                      "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
                      "/opt/service-python/python3 /firemage/input/hardware_guest.py\n")
            extra = {} if web_terminal is None else {"web_terminal": web_terminal}
            self.vm = self.harness.define(name, script, kind="persistent", memory_mib=384,
                rootfs={"kind": "local", "path": str(fixture.disk)}, network=self.attachment,
                files=[{"path": "run.sh", "content": script},
                       {"path": "hardware_guest.py", "content": Path(__file__).with_name("hardware_guest.py").read_text()}],
                **extra)
            item = route(port=10080)
            item["guest_family"] = "ipv6" if families == "ipv6" else "ipv4"
            config = definition(name + "-control", "tcp", [item])
            self.service = self.harness.request("POST", "/v1/service-maps", {
                "definition": config, "bindings": [{"route_id": item["id"], "vm_id": self.vm}]})
            self.port = config["listener"]["bind"]["port"]
            self.harness.action(self.vm, "start")
            wait_for("Hardware guest boot", lambda: "FIREMAGE_HARDWARE_READY" in self.harness.console(self.vm), 90)
            self.boot = wait_for("Hardware guest control", self.ready)["token"]

    @contextlib.contextmanager
    def owner(self):
        previous = self.harness.token
        self.harness.token = self.token
        try:
            yield
        finally:
            self.harness.token = previous

    def call(self, action):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=45)
        try:
            connection.request("POST", "/", json.dumps(action), {"Content-Type": "application/json"})
            response = connection.getresponse()
            assert response.status == 200
            return json.loads(response.read(65536))
        finally:
            connection.close()

    def ready(self):
        with contextlib.suppress(OSError, AssertionError):
            return self.call({"kind": "identity"})
        return None

    def status(self):
        return self.harness.request("GET", f"/v1/vms/{self.vm}/hardware")

    def grants(self, devices, recording=True):
        current = self.status()
        old = {item["device"]: item["id"] for item in current["desired"]["grants"]}
        grants = [{"id": old.get(device["id"], str(uuid.uuid4())), "device": device["id"], "access": access}
                  for device, access in devices]
        status = self.harness.request("PUT", f"/v1/vms/{self.vm}/hardware", {
            "revision": current["revision"], "desired": {"grants": grants, "recording": recording}})
        assert not status["error"], status
        self.call({"kind": "configure", "endpoints": status["endpoints"]})
        assert self.call({"kind": "identity"})["token"] == self.boot, "hardware edit rebooted the VM"
        return status

    def close(self):
        errors = []

        def attempt(label, operation):
            try:
                operation()
            except Exception as error:
                errors.append(f"{self.name} {label}: {error}")

        def revoke():
            current = self.status()
            self.harness.request("PUT", f"/v1/vms/{self.vm}/hardware", {
                "revision": current["revision"], "desired": {"grants": [], "recording": False}})

        def detach():
            self.service = self.harness.request("GET", f"/v1/service-maps/{self.service['id']}")
            self.service["definition"]["enabled"] = False
            self.service = self.harness.request("PUT", f"/v1/service-maps/{self.service['id']}", {
                "revision": self.service["revision"], "definition": self.service["definition"], "bindings": []})

        if self.vm:
            attempt("revoke", revoke)
        if self.service:
            with self.owner():
                attempt("service detach", detach)
                attempt("service delete", lambda: self.harness.request("DELETE",
                    f"/v1/service-maps/{self.service['id']}?revision={self.service['revision']}"))
        if self.vm:
            attempt("stop", lambda: self.harness.action(self.vm, "stop"))
            attempt("VM delete", lambda: self.harness.request("DELETE", f"/v1/vms/{self.vm}"))
        if self.network:
            attempt("network delete", lambda: self.harness.request("DELETE", f"/v1/networks/{self.network['name']}"))
        return errors
