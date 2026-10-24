"""Snapshot memory and copied client settings cannot transfer Hardware authority."""
import copy

from .harness import wait_for
from .ipv6_snapshot import cleanup
from .service_maps_model import definition, route


def verify(guest, snapshot, endpoints):
    harness = guest.harness
    original = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
    moved = copy.deepcopy(original)
    moved["network"] = harness.request("GET", f"/v1/networks/{guest.network['name']}/suggestion")
    target, service = None, None
    try:
        harness.request("PUT", f"/v1/vms/{guest.vm}", moved)
        spec = copy.deepcopy(original)
        spec["services"] = []
        spec["name"] = "hardware-snapshot-copy"
        target = harness.request("POST", "/v1/vms", spec)["id"]
        harness.vms.append(target)
        item = route(port=10080)
        item["guest_family"] = "ipv4"
        config = definition("hardware-snapshot-copy", "tcp", [item])
        service = harness.request("POST", "/v1/service-maps", {
            "definition": config, "bindings": [{"route_id": item["id"], "vm_id": target}]})
        probe = copy.copy(guest)
        probe.vm, probe.port = target, config["listener"]["bind"]["port"]
        harness.request("POST", f"/v1/vms/{target}/snapshots/restore", {"snapshot_id": snapshot})
        harness.action(target, "resume")
        wait_for("Hardware snapshot in a different VM", probe.ready)
        assert probe.call({"kind": "identity"})["token"] == guest.boot
        status = probe.status()
        assert not status["desired"]["grants"] and not any(status["endpoints"].values()), status
        for port in endpoints.values():
            if port:
                assert probe.call({"kind": "tcp-denied", "host": "gateway.firemage.internal", "port": port})["denied"], "snapshot inherited Hardware access"
        assert probe.call({"kind": "stream-exchange", "name": "before-snapshot"}).get("ok") is False
    finally:
        steps = []
        if service:
            def detach():
                nonlocal service
                config["enabled"] = False
                service = harness.request("PUT", f"/v1/service-maps/{service['id']}", {
                    "revision": service["revision"], "definition": config, "bindings": []})
            steps.extend((("detach snapshot service", detach), ("delete snapshot service", lambda:
                harness.request("DELETE", f"/v1/service-maps/{service['id']}?revision={service['revision']}"))))
        if target:
            steps.extend((("stop snapshot target", lambda: harness.action(target, "stop")),
                          ("delete snapshot target", lambda: harness.request("DELETE", f"/v1/vms/{target}"))))
        steps.append(("restore source definition", lambda: harness.request("PUT", f"/v1/vms/{guest.vm}", original)))
        cleanup(*steps)
