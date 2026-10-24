"""Real proxy replies, marked UDP, recovery, and foreign route retention."""
import json
from pathlib import Path
import sys

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import Guest, datagram, decoded
from .ipv6_snapshot import cleanup
from .policy_routing import routing_policy, rows
from .policy_routing_recovery import assert_closed_gate


def verify(harness, fixture, routing):
    guests = []
    catalog = None
    try:
        policy = routing_policy(fixture)
        catalog = harness.request("POST", "/v1/egress/policies", {"alias": "routing-proof", "policy": policy})
        for family in ("ipv4", "ipv6", "dual"):
            guest = Guest(harness, fixture, f"routing-{family}", family == "dual", ipv4_only=family == "ipv4")
            guests.append(guest)
            harness.request("PUT", f"/v1/vms/{guest.vm}/egress-policy", {"policy_id": catalog["id"]})
            guest.start()
            routing.assert_guest(guest)
            probe(guest)
        tokens = {guest.vm: guest.call({"kind": "identity"})["token"] for guest in guests}
        harness.stop_server()
        harness.start_server()
        for guest in guests:
            wait_for("routing recovery", guest.ready)
            assert guest.call({"kind": "identity"})["token"] == tokens[guest.vm], "recovery rebooted the guest"
            routing.assert_guest(guest)
            probe(guest)
        from .policy_routing_legacy import verify as legacy
        legacy(guests[-1], routing, probe)
        from .policy_routing_lifecycle import verify as installations
        installations(harness, fixture, routing, guests, probe)
        from .policy_routing_conflicts import verify as conflicts
        conflicts(harness, fixture, routing, guests, probe)
        from .policy_routing_recovery import verify as transitions
        transitions(harness, fixture, routing, guests, probe, catalog["id"])
        from .policy_routing_pending import verify as pending
        pending(harness, fixture, routing, probe, catalog["id"])
        changed_route(harness, guests[0])
        guests[0].close()
        guests.pop(0)
        for guest in guests:
            routing.assert_guest(guest)
            probe(guest)
    finally:
        steps = [(f"close routing guest {guest.vm}", guest.close) for guest in reversed(guests)]
        if catalog:
            steps.append(("delete routing policy", lambda: harness.request("DELETE", f"/v1/egress/policies/{catalog['id']}")))
        cleanup(*steps)
    from .policy_routing_cancellation import verify as cancellation
    cancellation(harness, fixture)
    print("PASS managed routing: IPv4/IPv6/dual, strict reverse path, proxy upstream fall-through, marked UDP, daemon recovery, shared last-TAP cleanup and foreign-route retention", flush=True)


def probe(guest):
    gateways = ([guest.fixture.gateway4] if guest.attachment.get("address") else []) + (
        [guest.fixture.gateway6] if guest.attachment.get("address6") else [])
    for gateway in gateways:
        result = guest.call({"kind": "proxy", "gateway": gateway, "host": guest.fixture.origin6,
                             "port": guest.fixture.port})
        assert result.get("status") == 200 and decoded(result) == b"ipv6-origin-ok", result
    family = "ipv4" if guest.attachment.get("address") else "ipv6"
    service = guest.add("udp", 10053, family)
    try:
        with datagram(service["host"], service["port"], b"marked-routing-proof"):
            pass
    finally:
        guest.remove(service["id"])


def route_authority(routes):
    """Ignore only the carrier flag added when the VMM closes its TAP descriptor."""
    assert isinstance(routes, list), routes
    result = []
    for route in routes:
        assert isinstance(route, dict), route
        flags = route.get("flags", [])
        assert isinstance(flags, list) and all(isinstance(flag, str) for flag in flags), route
        assert len(flags) == len(set(flags)), route
        projection = dict(route)
        if "flags" in route:
            projection["flags"] = [flag for flag in flags if flag != "linkdown"]
        result.append(projection)
    return result


def bounded_evidence(value):
    text = json.dumps(value)
    return value if len(text) <= 8192 else {"truncated": True, "json": text[:8192]}


def changed_route(harness, guest):
    tap = "fm" + guest.vm.replace("-", "")[:10]
    prefix, table = "198.18.251.99/32", "53001"
    arguments = ["-4", "route", "add", prefix, "table", table, "proto", "4", "dev", tap]
    report = {"stage": "add-route", "cleanup": {"route_deleted": False, "tap_removed": False}}
    added = False
    try:
        command("ip", *arguments)
        added = True
        try:
            original = rows("-4", "route", "show", "table", table)
            links = rows("link", "show", "dev", tap)
            report["original"], report["link_before"] = bounded_evidence(original), bounded_evidence(links)
            report["stage"] = "active-link"
            assert len(links) == 1, links
            before = links[0]
            report["link_before"] = bounded_evidence(before)
            identity = harness.data.stat()
            owner = f"fmvm1|{guest.vm}|{identity.st_dev:x}:{identity.st_ino:x}|{harness.route_table}|{harness.rule_priority}"
            pairs = [(guest.attachment.get(key), getattr(guest.fixture, gateway))
                     for key, gateway in (("address", "gateway4"), ("address6", "gateway6"))
                     if guest.attachment.get(key)]
            addresses = ";".join(f"{address},{gateway}" for address, gateway in pairs)
            alias = f"fmtap1|{guest.vm}|{identity.st_dev:x}:{identity.st_ino:x}|{harness.route_table}|{harness.rule_priority}|a|{addresses}"
            assert "UP" in before["flags"] and before["ifalias"] == alias, before
            assert type(before["ifindex"]) is int and before["ifindex"] > 0, before
            report["stage"] = "stop-refusal"
            try:
                harness.request("POST", f"/v1/vms/{guest.vm}/actions", {"action": "stop"}, timeout=120)
            except AssertionError as error:
                stop_error = str(error)
            else:
                stop_error = ""
            retained = rows("-4", "route", "show", "table", table)
            links = rows("link", "show", "dev", tap)
            report.update({"retained": bounded_evidence(retained), "link": bounded_evidence(links),
                           "stop_error": stop_error[:4096]})
            assert "foreign route" in stop_error, stop_error or "Stop deleted a TAP with a foreign route"
            report["stage"] = "route-retention"
            assert route_authority(retained) == route_authority(original), (original, retained)
            assert len(retained) == 1 and retained[0]["dst"].split("/")[0] == prefix.split("/")[0] and retained[0]["dev"] == tap and int(retained[0]["protocol"]) == 4, retained
            report["stage"] = "link-retention"
            assert len(links) == 1, links
            link = links[0]
            report["link"] = bounded_evidence(link)
            assert "UP" in link["flags"] and link["ifindex"] == before["ifindex"], link
            assert link["ifalias"] == alias.replace("|a|", "|r|", 1), link
            report["stage"] = "drop-gate"
            assert_closed_gate(guest, tap, owner, require_down=False)
        finally:
            if added:
                failure = sys.exception()
                try:
                    command("ip", "-4", "route", "del", *arguments[3:])
                    report["cleanup"]["route_deleted"] = True
                except Exception as error:
                    report["cleanup"]["error"] = str(error)[:4096]
                    if failure is None:
                        raise
                    failure.add_note(f"Foreign-route cleanup failed: {error}")
        report["stage"] = "stop-retry"
        harness.request("POST", f"/v1/vms/{guest.vm}/actions", {"action": "stop"}, timeout=120)
        assert not Path("/sys/class/net", tap).exists()
        report["cleanup"]["tap_removed"] = True
        report["stage"] = "complete"
    except BaseException as error:
        report["error"] = str(error)[:4096]
        raise
    finally:
        (harness.results / "routing-foreign-route.json").write_text(json.dumps(report, indent=2))
