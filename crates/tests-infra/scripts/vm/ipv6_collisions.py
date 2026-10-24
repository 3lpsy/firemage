"""Fresh host-address reservations fence featureless surviving guests after daemon outage."""
import json

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import request
from .security import socket_process


def verify(guests):
    report = []
    for guest in guests:
        harness = guest.harness
        guest.policy({"mode": "unrestricted"})
        harness.request("PATCH", f"/v1/vms/{guest.vm}/monitoring", {"network": False, "level": "metadata"})
        for identifier in list(guest.maps):
            guest.remove(identifier)
        current = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
        assert not current.get("services") and not current.get("egress") and not current.get("egress_policies"), current
        assert not current.get("monitoring", {}).get("network", False), current
        for key in ("address6", "address"):
            if not guest.attachment.get(key):
                continue
            report.append(_collision(guest, key))
        guest.control = guest.add("tcp", 10080, "ipv6")
        wait_for("restored collision fixture control", guest.ready)
    (guests[0].harness.results / "ipv6-host-collisions.json").write_text(json.dumps(report, indent=2))
    print("PASS IPv4/IPv6 daemon recovery: featureless VMs quarantined on fresh host identity collision", flush=True)


def _collision(guest, key):
    harness = guest.harness
    address = guest.attachment[key]
    family, prefix = ("-6", 128) if key == "address6" else ("-4", 32)
    interface = "fmc" + guest.vm.replace("-", "")[:9]
    tap = "fm" + guest.vm.replace("-", "")[:10]
    path = harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock"
    process = socket_process(path)
    token = request(address, 10080, {"kind": "identity"})["token"]
    marker = harness.data / "egress-pending" / guest.vm
    created = False
    try:
        harness.server.kill()
        harness.server.wait(timeout=15)
        harness.server = None
        command("ip", "link", "add", interface, "type", "dummy")
        created = True
        command("ip", "link", "set", interface, "up")
        arguments = ["ip", family, "addr", "add", f"{address}/{prefix}", "dev", interface]
        if family == "-6":
            arguments.append("nodad")
        command(*arguments)
        harness.start_server()
        for _ in range(2):
            current = harness.request("GET", f"/v1/vms/{guest.vm}")
            assert marker.exists(), current
            assert "recovery failed" in current.get("error", "").lower(), current
            state = json.loads(command("ip", "-j", "link", "show", "dev", tap).stdout)[0]
            assert "UP" not in state["flags"], state
            rules = command("nft", "list", "table", "netdev", tap + "pending").stdout
            assert "policy drop" in rules, rules
            assert socket_process(path) == process, "address collision recovery replaced the VMM"
            harness.action(guest.vm, "refresh")
        command("ip", "link", "delete", interface)
        created = False
        harness.action(guest.vm, "refresh")
        assert not marker.exists(), harness.request("GET", f"/v1/vms/{guest.vm}")
        def recovered():
            try:
                return request(address, 10080, {"kind": "identity"})
            except (OSError, AssertionError):
                return None
        current = wait_for("featureless network collision repair", recovered)
        assert current["token"] == token and socket_process(path) == process
        return {"vm": guest.vm, "family": family, "quarantined": True, "same_process": True, "repaired": True}
    finally:
        if created:
            command("ip", "link", "delete", interface)
        if harness.server is None:
            harness.start_server()
        assert interface not in [row["ifname"] for row in json.loads(command("ip", "-j", "link").stdout)]
