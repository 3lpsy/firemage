"""Foreign same-name objects and conflicting routing selectors survive rejected admission."""
import json
from pathlib import Path

from .ipv6 import command
from .ipv6_snapshot import cleanup
from .policy_routing import MANAGED_PRIORITY, MANAGED_TABLE, rows


def verify(harness, fixture, routing, survivors, probe):
    survivor = survivors[-1]
    report = []
    for kind in ("table", "priority", "tap", "firewall"):
        attachment = harness.request("GET", f"/v1/networks/{survivor.network['name']}/suggestion")
        vm = harness.define(f"routing-conflict-{kind}", "sleep 600\n", kind="persistent",
                            network=attachment)
        tap = "fm" + vm.replace("-", "")[:10]
        created = False
        try:
            created = True
            setup(kind, tap)
            before = foreign_state(kind, tap)
            try:
                harness.action(vm, "start", timeout=120)
            except AssertionError as error:
                assert "HTTP 4" in str(error) or "HTTP 5" in str(error), error
            else:
                raise AssertionError(f"Start accepted a foreign {kind} conflict")
            assert foreign_state(kind, tap) == before, f"Rejected Start changed foreign {kind}"
            if kind != "tap":
                assert not Path("/sys/class/net", tap).exists(), f"Rejected Start left TAP {tap}"
            report.append({"kind": kind, "foreign_preserved": True})
        finally:
            steps = []
            if created:
                steps.append((f"remove fixture {kind}", lambda: teardown(kind, tap)))
            steps.extend((("stop rejected VM", lambda: harness.action(vm, "stop")),
                          ("delete rejected VM", lambda: harness.request("DELETE", f"/v1/vms/{vm}"))))
            cleanup(*steps)
        # Admission conflict may fence existing owned guests; explicit repair proves reopening.
        for survivor in survivors:
            harness.action(survivor.vm, "refresh")
            routing.assert_guest(survivor)
            probe(survivor)
    earlier_policy(harness, survivor, routing, probe, report)
    (harness.results / "routing-conflicts.json").write_text(json.dumps(report, indent=2))
    print("PASS policy routing conflicts: foreign table, priority, same-name TAP/firewall and earlier policy preserved", flush=True)


def setup(kind, tap):
    if kind == "table":
        command("ip", "-4", "route", "add", "198.18.252.99/32", "dev", "lo",
                "table", MANAGED_TABLE, "proto", "4")
    elif kind == "priority":
        command("ip", "-4", "rule", "add", "priority", MANAGED_PRIORITY,
                "from", "198.18.252.98/32", "lookup", "53002", "protocol", "4")
    elif kind == "tap":
        command("ip", "tuntap", "add", "dev", tap, "mode", "tap")
        command("ip", "link", "set", "dev", tap, "alias", "foreign-routing-fixture")
    else:
        command("nft", "add", "table", "netdev", tap, "{", "comment", '"foreign-routing-fixture"', ";", "}")


def teardown(kind, tap):
    if kind == "table":
        command("ip", "-4", "route", "del", "198.18.252.99/32", "dev", "lo",
                "table", MANAGED_TABLE, "proto", "4")
    elif kind == "priority":
        command("ip", "-4", "rule", "del", "priority", MANAGED_PRIORITY,
                "from", "198.18.252.98/32", "lookup", "53002", "protocol", "4")
    elif kind == "tap":
        command("ip", "link", "del", "dev", tap)
    else:
        command("nft", "delete", "table", "netdev", tap)


def foreign_state(kind, tap):
    if kind == "table":
        return [row for row in rows("-4", "route", "show", "table", str(MANAGED_TABLE))
                if row.get("dst", "").split("/")[0] == "198.18.252.99"]
    if kind == "priority":
        return [row for row in rows("-4", "rule", "show")
                if row["priority"] == MANAGED_PRIORITY and row.get("src", "").split("/")[0] == "198.18.252.98"]
    if kind == "tap":
        return rows("-d", "link", "show", "dev", tap)
    return json.loads(command("nft", "-j", "list", "table", "netdev", tap).stdout)


def earlier_policy(harness, guest, routing, probe, report):
    family, address, prefix = ("-4", guest.attachment["address"], 32) if guest.attachment.get("address") \
        else ("-6", guest.attachment["address6"], 128)
    destination = f"{address}/{prefix}"
    rule = [family, "rule", "add", "priority", "90", "to", destination, "lookup", "53003", "protocol", "4"]
    route = [family, "route", "add", "unreachable", destination, "table", "53003", "proto", "4"]
    command("ip", *route)
    added = False
    try:
        command("ip", *rule)
        added = True
        before = rows(family, "rule", "show"), rows(family, "route", "show", "table", "53003")
        try:
            harness.action(guest.vm, "refresh")
        except AssertionError:
            pass
        current = harness.request("GET", f"/v1/vms/{guest.vm}")
        assert current.get("error"), current
        tap = "fm" + guest.vm.replace("-", "")[:10]
        assert "UP" not in rows("link", "show", "dev", tap)[0]["flags"]
        assert before == (rows(family, "rule", "show"), rows(family, "route", "show", "table", "53003"))
        report.append({"kind": "earlier-policy", "quarantined": True, "foreign_preserved": True})
    finally:
        if added:
            command("ip", family, "rule", "del", *rule[3:])
        command("ip", family, "route", "del", *route[3:])
    harness.action(guest.vm, "refresh")
    routing.assert_guest(guest)
    probe(guest)
