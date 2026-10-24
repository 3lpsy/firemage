"""Generic overlapping policy routes around the private IPv6 server/direct suites."""
import http.client
import json
from pathlib import Path
import sys

from .ipv6 import command

TABLE, PRIORITY = 52999, 5270
MANAGED_TABLE, MANAGED_PRIORITY = 61822, 100


def routing_policy(fixture):
    """Grant the literal routed origin while retaining the fixture's exact request limits."""
    policy = fixture.policy()
    for rule in list(policy["http"]["rules"]):
        if rule["host"] == fixture.host6:
            policy["http"]["rules"].append({**rule, "host": fixture.origin6,
                                           "allowed_ips": [f"{fixture.origin6}/128"]})
    return policy


def record_transitions(harness, key, value):
    path = harness.results / "routing-transitions.json"
    report = json.loads(path.read_text()) if path.exists() else {}
    if isinstance(report, list):
        report = {"transitions": report}
    report[key] = value
    path.write_text(json.dumps(report, indent=2))


def rows(*arguments):
    if len(arguments) == 5 and arguments[1:4] == ("route", "show", "table"):
        # ip returns an error for an absent table; the all-table dump gives an unambiguous empty result.
        return [row for row in json.loads(command("ip", "-j", "-N", arguments[0], "route", "show", "table", "all").stdout)
                if table_number(row) == int(arguments[4])]
    return json.loads(command("ip", "-j", "-N", *arguments).stdout)


def table_number(row):
    return int(row.get("table", 254))


def is_managed_rule(row, table, priority):
    return (set(row) == {"priority", "src", "table", "protocol"}
            and row["priority"] == priority and row["src"] == "all"
            and str(row["table"]) == str(table) and str(row["protocol"]) == "242")


class PolicyRouting:
    def __init__(self, harness, fixture):
        self.harness, self.fixture = harness, fixture
        self.added = []
        self.controls = {}
        self.before = None

    def snapshot(self, *, include_managed=True):
        snapshot = {}
        for family in ("-4", "-6"):
            rules = rows(family, "rule", "show")
            if not include_managed:
                for index, rule in enumerate(rules):
                    if is_managed_rule(rule, self.harness.route_table, self.harness.rule_priority):
                        # Remove one exact owned insertion; duplicates and changed selectors remain visible.
                        rules = rules[:index] + rules[index + 1:]
                        break
            snapshot[family] = {"rules": rules,
                                "routes": rows(family, "route", "show", "table", str(TABLE))}
        return snapshot

    def __enter__(self):
        # The caller created a private host namespace; these globals never touch the outer runner.
        try:
            assert not any(row["priority"] == PRIORITY for family in ("-4", "-6")
                           for row in rows(family, "rule", "show")), "fixture priority is occupied"
            assert not any(rows(family, "route", "show", "table", str(TABLE))
                           for family in ("-4", "-6")), "fixture table is occupied"
            for name in ("all/rp_filter", "default/rp_filter", "all/src_valid_mark", "default/src_valid_mark"):
                path = Path("/proc/sys/net/ipv4/conf", name)
                self.controls[path] = path.read_text()
                path.write_text("1\n")
            fixture = self.fixture
            for family, prefix, extra in (("-4", fixture.pool4, []),
                                         ("-6", fixture.pool6, ["via", fixture.router6]),
                                         ("-6", f"{fixture.prefix}:2::/64", ["via", fixture.router6])):
                route = [family, "route", "add", prefix, "table", str(TABLE), "proto", "4",
                         *extra, "dev", fixture.host_link]
                command("ip", *route)
                self.added.append([family, "route", "del", *route[3:]])
            for family in ("-4", "-6"):
                rule = [family, "rule", "add", "priority", str(PRIORITY), "lookup", str(TABLE), "protocol", "4"]
                command("ip", *rule)
                self.added.append([family, "rule", "del", *rule[3:]])
            self.before = self.snapshot()
            self.upstream()
            return self
        except BaseException:
            self.__exit__(*sys.exc_info())
            raise

    def upstream(self):
        fixture = self.fixture
        selected = rows("-6", "route", "get", fixture.origin6)[0]
        assert table_number(selected) == TABLE and selected["dev"] == fixture.host_link, selected
        connection = http.client.HTTPConnection(fixture.origin6, fixture.port, timeout=10)
        try:
            connection.request("GET", "/allowed/routing", headers={"Authorization": "Bearer ipv6-fixture-credential"})
            response = connection.getresponse()
            assert response.status == 200 and response.read() == b"ipv6-origin-ok"
        finally:
            connection.close()

    def assert_guest(self, guest):
        tap = "fm" + guest.vm.replace("-", "")[:10]
        alias = Path("/sys/class/net", tap, "ifalias").read_text().strip().split("|")
        identity = guest.harness.data.stat()
        assert alias[:5] == ["fmtap1", guest.vm, f"{identity.st_dev:x}:{identity.st_ino:x}",
                            str(guest.harness.route_table), str(guest.harness.rule_priority)], alias
        assert alias[5] == "a", alias
        for family, address, gateway in (("-4", guest.attachment.get("address"), guest.fixture.gateway4),
                                         ("-6", guest.attachment.get("address6"), guest.fixture.gateway6)):
            if not address:
                continue
            for lookup in ([], ["from", gateway], ["from", gateway, "fibmatch"]):
                selected = rows(family, "route", "get", address, *lookup)[0]
                assert selected["dev"] == tap and table_number(selected) == guest.harness.route_table, selected
            rules = [row for row in rows(family, "rule", "show") if row["priority"] == guest.harness.rule_priority]
            assert len(rules) == 1 and table_number(rules[0]) == guest.harness.route_table and int(rules[0]["protocol"]) == 242, rules
        self.upstream()
        assert self.snapshot(include_managed=False) == self.before, "Firemage changed the competing policy"

    def __exit__(self, kind, error, trace):
        problems = []
        evidence = {"competing_policy_before": self.before, "complete": error is None}
        try:
            evidence["competing_policy_after"] = self.snapshot()
            if self.before is not None and evidence["competing_policy_after"] != self.before:
                problems.append("competing policy changed")
            if error is None:
                for family in ("-4", "-6"):
                    assert not rows(family, "route", "show", "table", str(MANAGED_TABLE)), "owned guest routes leaked"
                    assert all(row["priority"] != MANAGED_PRIORITY for row in rows(family, "rule", "show")), "owned family rule leaked"
                tables = json.loads(command("nft", "-j", "list", "tables").stdout)["nftables"]
                assert all(item.get("table", {}).get("name") != f"fmrouting{MANAGED_TABLE}" for item in tables), "owned marker leaked"
        except Exception as failure:
            problems.append(str(failure))
        finally:
            for arguments in reversed(self.added):
                try:
                    command("ip", *arguments)
                except Exception as failure:
                    problems.append(str(failure))
            for path, value in self.controls.items():
                path.write_text(value)
                assert path.read_text() == value
            evidence["cleanup_problems"] = problems
            (self.harness.results / "policy-routing.json").write_text(json.dumps(evidence, indent=2))
        if problems:
            if error is not None:
                error.add_note("Policy routing cleanup: " + "; ".join(problems))
            else:
                raise AssertionError(problems)
