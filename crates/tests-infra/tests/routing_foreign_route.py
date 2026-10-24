"""Drive foreign-route refusal through the fixture, including carrier loss and cleanup."""
import contextlib
import copy
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import policy_routing_cases as cases, policy_routing_recovery as recovery


class ForeignRoute(unittest.TestCase):
    def drive(self, mutate=None, mutate_link=None, *, gate_policy="drop"):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            vm = str(uuid.uuid4())
            tap = "fm" + vm.replace("-", "")[:10]
            inode = root.stat()
            identity = f"{inode.st_dev:x}:{inode.st_ino:x}"
            owner = f"fmvm1|{vm}|{identity}|61822|100"
            alias = f"fmtap1|{vm}|{identity}|61822|100|a|192.0.2.2,192.0.2.1"
            link = {"ifindex": 41, "flags": ["UP", "LOWER_UP"], "ifalias": alias}
            original = {"dst": "198.18.251.99", "dev": tap, "table": "53001",
                        "protocol": "4", "scope": "253", "flags": []}
            state = {"route": None, "link": link, "stops": 0, "commands": []}

            def command(*arguments):
                state["commands"].append(arguments)
                operation = arguments[3]
                self.assertEqual(arguments, ("ip", "-4", "route", operation,
                    "198.18.251.99/32", "table", "53001", "proto", "4", "dev", tap))
                self.assertIn(operation, ("add", "del"))
                state["route"] = [copy.deepcopy(original)] if operation == "add" else None

            def rows(*arguments):
                if arguments == ("link", "show", "dev", tap):
                    return [copy.deepcopy(state["link"])]
                self.assertEqual(arguments, ("-4", "route", "show", "table", "53001"))
                return copy.deepcopy(state["route"])

            def request(method, path, body=None, *, timeout=None):
                self.assertEqual((method, path, body, timeout),
                    ("POST", f"/v1/vms/{vm}/actions", {"action": "stop"}, 120))
                state["stops"] += 1
                if state["stops"] == 1:
                    state["route"][0]["flags"] = ["linkdown"]
                    state["link"]["flags"] = ["UP", "NO-CARRIER"]
                    state["link"]["ifalias"] = alias.replace("|a|", "|r|")
                    if mutate:
                        mutate(state["route"])
                    if mutate_link:
                        mutate_link(state["link"])
                    raise AssertionError("foreign route references owned TAP")
                self.assertIsNone(state["route"], "retry preceded explicit foreign-route deletion")

            def gate(*arguments):
                self.assertEqual(arguments, ("nft", "-j", "list", "table", "netdev", tap + "pending"))
                return SimpleNamespace(stdout=json.dumps({"nftables": [
                    {"table": {"family": "netdev", "name": tap + "pending", "comment": owner}},
                    {"chain": {"family": "netdev", "table": tap + "pending", "name": "ingress",
                               "dev": tap, "type": "filter", "hook": "ingress", "prio": -501,
                               "policy": gate_policy}}]}))

            harness = SimpleNamespace(data=root, results=root, request=request,
                                      route_table=61822, rule_priority=100)
            guest = SimpleNamespace(vm=vm, harness=harness,
                fixture=SimpleNamespace(gateway4="192.0.2.1", gateway6="2001:db8::1"),
                attachment={"address": "192.0.2.2"})
            failure = None
            with patch.object(cases, "command", side_effect=command), \
                    patch.object(cases, "rows", side_effect=rows), \
                    patch.object(recovery, "rows", side_effect=rows), \
                    patch.object(recovery, "transition_command", side_effect=gate), \
                    contextlib.redirect_stdout(io.StringIO()):
                try:
                    cases.changed_route(harness, guest)
                except AssertionError as error:
                    failure = error
            self.assertEqual([call[3] for call in state["commands"]], ["add", "del"])
            self.assertIsNone(state["route"])
            report_path = root / "routing-foreign-route.json"
            report = json.loads(report_path.read_text()) if report_path.exists() else None
            return failure, report, state

    def test_carrier_loss_keeps_route_authority_and_completes_cleanup(self):
        failure, report, state = self.drive()
        self.assertIsNone(failure, str(failure))
        self.assertEqual(state["stops"], 2)
        self.assertTrue(report["cleanup"]["route_deleted"])
        self.assertTrue(report["cleanup"]["tap_removed"])
        self.assertEqual(report["original"][0]["flags"], [])
        self.assertEqual(report["retained"][0]["flags"], ["linkdown"])
        self.assertEqual(report["link_before"]["ifindex"], report["link"]["ifindex"])
        self.assertEqual(report["stage"], "complete")

    def test_changed_authority_extra_routes_and_malformed_flags_still_fail(self):
        changes = {"dst": "198.18.251.98", "table": "53002", "protocol": "242",
                   "scope": "0", "metric": 7, "dev": "foreign", "gateway": "192.0.2.99",
                   "type": "unreachable", "prefsrc": "192.0.2.99", "pref": "high",
                   "unknown": "x" * 100000}
        mutations = [(key, lambda rows, key=key, value=value: rows[0].__setitem__(key, value))
                     for key, value in changes.items()]
        mutations += [("extra-route", lambda rows: rows.append(copy.deepcopy(rows[0])))]
        for flags in (["linkdown", "onlink"], "linkdown", [4], ["linkdown", "linkdown"]):
            mutations.append((str(flags), lambda rows, flags=flags: rows[0].__setitem__("flags", flags)))
        for name, mutate in mutations:
            with self.subTest(name=name):
                failure, report, state = self.drive(mutate)
                self.assertIsNotNone(failure)
                self.assertEqual(state["stops"], 1)
                self.assertTrue(report["cleanup"]["route_deleted"])
                self.assertTrue(report["error"])
                self.assertEqual(report["stage"], "route-retention")
                self.assertLessEqual(len(report["error"]), 4096)
                self.assertLess(len(json.dumps(report)), 40000)

    def test_admin_down_changed_index_alias_or_open_gate_still_fail(self):
        mutations = [lambda link: link.__setitem__("flags", ["NO-CARRIER"]),
                     lambda link: link.__setitem__("ifindex", 42),
                     lambda link: link.__setitem__("ifalias", link["ifalias"] + ";198.51.100.2,198.51.100.1")]
        for mutate in mutations:
            with self.subTest(mutate=mutate):
                failure, report, state = self.drive(mutate_link=mutate)
                self.assertIsNotNone(failure)
                self.assertEqual(state["stops"], 1)
                self.assertTrue(report["cleanup"]["route_deleted"])
                self.assertEqual(report["stage"], "link-retention")
        failure, report, state = self.drive(gate_policy="accept")
        self.assertIsNotNone(failure)
        self.assertTrue(report["cleanup"]["route_deleted"])
        self.assertEqual(state["stops"], 1)
        self.assertEqual(report["stage"], "drop-gate")


if __name__ == "__main__":
    unittest.main()
