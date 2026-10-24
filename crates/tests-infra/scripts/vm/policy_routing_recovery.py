"""Recover durable routing transition states around surviving real dual-stack guests."""
import json
from pathlib import Path
import subprocess

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import Guest
from .ipv6_snapshot import cleanup
from .policy_routing import record_transitions, rows
from .security import socket_process


def verify(harness, fixture, routing, survivors, probe, policy_id):
    report = []
    for phase in ("c", "a", "f", "x", "r"):
        guest = Guest(harness, fixture, f"routing-phase-{phase}", dual=True)
        try:
            harness.request("PUT", f"/v1/vms/{guest.vm}/egress-policy", {"policy_id": policy_id})
            guest.start()
            token = guest.call({"kind": "identity"})["token"]
            api = harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock"
            pid = socket_process(api)
            tap = "fm" + guest.vm.replace("-", "")[:10]
            harness.stop_server()
            try:
                set_transition(guest, phase)
            finally:
                harness.start_server()
            assert socket_process(api) == pid, "routing transition replaced the VMM"
            current = harness.request("GET", f"/v1/vms/{guest.vm}")
            if phase == "r":
                assert current.get("error"), current
                assert "UP" not in rows("link", "show", "dev", tap)[0]["flags"]
            else:
                assert current["state"] == "running" and current.get("error") is None, current
                assert "UP" in rows("link", "show", "dev", tap)[0]["flags"]
                harness.action(guest.vm, "refresh")
                wait_for("routing transition repair", guest.ready)
                assert socket_process(api) == pid
                assert guest.call({"kind": "identity"})["token"] == token
                routing.assert_guest(guest)
                probe(guest)
            harness.action(guest.vm, "stop")
            assert not Path("/sys/class/net", tap).exists()
            for family, key in (("-4", "address"), ("-6", "address6")):
                assert not any(row.get("dst", "").split("/")[0] == guest.attachment[key]
                    for row in rows(family, "route", "show", "table", str(harness.route_table)))
            for survivor in survivors:
                routing.assert_guest(survivor)
                probe(survivor)
            report.append({"phase": phase, "same_live_process": True, "both_families_retired": True})
            record_transitions(harness, "transitions", report)
        finally:
            if harness.server is None:
                harness.start_server()
            cleanup(("close transition guest", guest.close))
    final_shared_cleanup(harness, report)
    record_transitions(harness, "transitions", report)
    print("PASS routing transitions: Creating, Active missing route/rule, Fencing/Fenced repair, Removing Stop, interrupted final shared cleanup", flush=True)


def transition_command(*arguments, **kwargs):
    try:
        return command(*arguments, **kwargs)
    except subprocess.CalledProcessError as error:
        raise AssertionError(f"routing transition command failed: {error.cmd}: {error.stderr[-4096:]}") from error


def active_projection(guest, tap):
    harness = guest.harness
    alias = Path("/sys/class/net", tap, "ifalias").read_text().strip().split("|")
    identity = harness.data.stat()
    pairs = [("-4", "address", guest.fixture.gateway4, 32, "link", 0),
             ("-6", "address6", guest.fixture.gateway6, 128, "global", 1024)]
    pairs = [pair for pair in pairs if guest.attachment.get(pair[1])]
    addresses = ";".join(f"{guest.attachment[key]},{gateway}" for _, key, gateway, *_ in pairs)
    assert alias == ["fmtap1", guest.vm, f"{identity.st_dev:x}:{identity.st_ino:x}",
                     str(harness.route_table), str(harness.rule_priority), "a", addresses], alias
    links = rows("link", "show", "dev", tap)
    assert len(links) == 1 and "UP" in links[0]["flags"], links
    for family, key, gateway, prefix, scope, metric in pairs:
        address = guest.attachment[key]
        routes = [row for row in rows(family, "route", "show", "table", str(harness.route_table))
                  if row.get("dst", "").split("/")[0] == address]
        assert len(routes) == 1, routes
        route = routes[0]
        assert set(route) <= {"dst", "table", "type", "protocol", "scope", "dev", "prefsrc", "metric", "flags", "pref"}, route
        assert route["dst"] in (address, f"{address}/{prefix}"), route
        assert int(route["table"]) == harness.route_table and int(route["protocol"]) == 242, route
        assert route.get("type", "unicast") in ("unicast", 1, "1"), route
        assert route["dev"] == tap and route["prefsrc"] == gateway, route
        assert int(route.get("metric", metric)) == metric and route.get("flags", []) == [], route
        assert route.get("scope", 0) in (("link", 253, "253") if scope == "link" else ("global", 0, "0")), route
        assert route.get("pref", "medium") in ("medium", 0, "0"), route
        rules = [row for row in rows(family, "rule", "show") if row["priority"] == harness.rule_priority]
        assert len(rules) == 1 and set(rules[0]) == {"priority", "src", "table", "protocol"}, rules
        assert rules[0]["src"] == "all" and int(rules[0]["table"]) == harness.route_table and int(rules[0]["protocol"]) == 242, rules
    return alias, pairs


def set_transition(guest, phase, *, pending=False):
    assert phase in ("c", "a", "f", "x", "r"), phase
    harness = guest.harness
    tap = "fm" + guest.vm.replace("-", "")[:10]
    alias, pairs = active_projection(guest, tap)
    owner = "|".join(["fmvm1", *alias[1:5]])
    closed = pending or phase in ("f", "x", "r")
    tables = json.loads(transition_command("nft", "-j", "list", "tables").stdout)["nftables"]
    assert all(row.get("table", {}).get("name") != tap + "pending" for row in tables), tables
    if closed:
        script = f'add table netdev {tap}pending {{ comment "{owner}"; }}\n' \
            f'add chain netdev {tap}pending ingress {{ type filter hook ingress device "{tap}" priority -501; policy drop; }}\n'
        transition_command("nft", "-f", "-", input=script)
    alias[5] = phase
    transition_command("ip", "link", "set", "dev", tap, "alias", "|".join(alias))
    # DOWN retires ordinary routes in both families, so delete proved routes while still UP.
    for family, key, gateway, prefix, scope, metric in pairs:
        destination = f"{guest.attachment[key]}/{prefix}"
        transition_command("ip", family, "route", "del", destination, "table", harness.route_table,
                           "proto", "242", "metric", metric, "scope", scope, "dev", tap, "src", gateway)
    if closed:
        transition_command("ip", "link", "set", "dev", tap, "down")
    for family, key, _gateway, prefix, _scope, metric in pairs:
        destination = f"{guest.attachment[key]}/{prefix}"
        if phase == "x" or phase == "f" and family == "-4":
            transition_command("ip", family, "route", "add", "unreachable", destination,
                               "table", harness.route_table, "proto", "242", "metric", metric)
        # Fencing is interrupted after the IPv4 fence; IPv6 remains absent after DOWN.
        if phase == "a":
            transition_command("ip", family, "rule", "del", "priority", harness.rule_priority,
                               "lookup", harness.route_table, "protocol", "242")
    link = rows("link", "show", "dev", tap)[0]
    assert link["ifalias"] == "|".join(alias) and ("UP" in link["flags"]) == (not closed), link
    if closed:
        assert_closed_gate(guest, tap, owner)
    for family, key, _gateway, prefix, _scope, metric in pairs:
        address = guest.attachment[key]
        routes = [row for row in rows(family, "route", "show", "table", str(harness.route_table))
                  if row.get("dst", "").split("/")[0] == address]
        if phase == "x" or phase == "f" and family == "-4":
            assert len(routes) == 1, routes
            route = routes[0]
            assert set(route) <= {"dst", "table", "type", "protocol", "scope", "metric", "flags", "pref", "dev"}, route
            assert route["dst"] in (address, f"{address}/{prefix}"), route
            assert int(route["table"]) == harness.route_table and int(route["protocol"]) == 242, route
            assert route["type"] in ("unreachable", 7, "7") and int(route.get("metric", 0)) == metric, route
            assert route.get("scope", 0) in ("global", 0, "0") and route.get("flags", []) == [], route
            assert route.get("pref", "medium") in ("medium", 0, "0"), route
            assert route.get("dev") in (None, "lo") if family == "-6" else "dev" not in route, route
        else:
            assert routes == [], routes
        rules = [row for row in rows(family, "rule", "show") if row["priority"] == harness.rule_priority]
        assert not rules if phase == "a" else len(rules) == 1, rules
    return owner


def assert_closed_gate(guest, tap, owner, *, require_down=True):
    objects = json.loads(transition_command("nft", "-j", "list", "table", "netdev", tap + "pending").stdout)["nftables"]
    actual = [{kind: {key: value for key, value in item.items() if key != "handle"}}
              for row in objects for kind, item in row.items() if kind != "metainfo"]
    expected = [{"table": {"family": "netdev", "name": tap + "pending", "comment": owner}},
                {"chain": {"family": "netdev", "table": tap + "pending", "name": "ingress",
                           "dev": tap, "type": "filter", "hook": "ingress", "prio": -501, "policy": "drop"}}]
    assert actual == expected, actual
    assert ("UP" not in rows("link", "show", "dev", tap)[0]["flags"]) == require_down


def final_shared_cleanup(harness, report):
    directory = harness.directory / "routing-interrupted-last"
    directory.mkdir(mode=0o700)
    table, priority = 61824, 102
    assert not any(row["priority"] == priority for family in ("-4", "-6") for row in rows(family, "rule", "show"))
    assert not any(rows(family, "route", "show", "table", str(table)) for family in ("-4", "-6"))
    command("nft", "add", "table", "inet", f"fmrouting{table}", "{", "comment",
            f'"fmroute1|{table}|{priority}|242"', ";", "}")
    # This is the durable state after the last TAP/route retires, before either family rule.
    for family in ("-4", "-6"):
        command("ip", family, "rule", "add", "priority", priority, "lookup", table, "protocol", "242")
    with (harness.results / "interrupted-last-cleanup.log").open("wb") as output:
        result = subprocess.run([harness.binary, "direct", "--data-dir", directory,
            "--network-route-table", str(table), "--network-rule-priority", str(priority),
            "dispose", "--yes", "--force"], env=harness.env, stdout=output, stderr=output, timeout=120)
    assert result.returncode == 0, (harness.results / "interrupted-last-cleanup.log").read_text()
    assert not directory.exists()
    for family in ("-4", "-6"):
        assert not any(row["priority"] == priority for row in rows(family, "rule", "show"))
    tables = json.loads(command("nft", "-j", "list", "tables").stdout)["nftables"]
    assert all(row.get("table", {}).get("name") != f"fmrouting{table}" for row in tables)
    report.append({"phase": "last-TAP-already-removed", "production_shared_cleanup": True})
