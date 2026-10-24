"""Exercise transition selectors and DOWN retirement through the actual fixture helper."""
import contextlib
import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import policy_routing_recovery as transition

REAL_READ_TEXT = Path.read_text
ID = "01234567-89ab-cdef-0123-456789abcdef"
TAP = "fm0123456789"


class State:
    def __init__(self, root):
        self.guest = SimpleNamespace(vm=ID, harness=SimpleNamespace(data=root, route_table=61822, rule_priority=100),
            fixture=SimpleNamespace(gateway4="198.19.253.1", gateway6="2001:db8:17::1"),
            attachment={"address": "198.19.253.4", "address6": "2001:db8:17::4"})
        identity = root.stat()
        self.alias = f"fmtap1|{ID}|{identity.st_dev:x}:{identity.st_ino:x}|61822|100|a|198.19.253.4,198.19.253.1;2001:db8:17::4,2001:db8:17::1"
        self.up, self.gate, self.calls = True, None, []
        self.routes, self.rules = {}, {}
        for family, key, gateway, metric, scope in (("-4", "address", "198.19.253.1", 0, "253"),
                ("-6", "address6", "2001:db8:17::1", 1024, "0")):
            self.routes[family] = [{"dst": self.guest.attachment[key], "dev": TAP, "table": "61822",
                "protocol": "242", "prefsrc": gateway, "metric": metric, "scope": scope, "flags": []}]
            self.rules[family] = [{"priority": 100, "src": "all", "table": "61822", "protocol": "242"}]

    def rows(self, *args):
        if args[0] == "link":
            return [{"flags": ["UP"] if self.up else [], "ifalias": self.alias}]
        return copy.deepcopy(self.routes[args[0]] if args[1] == "route" else self.rules[args[0]])

    def command(self, *args, **kwargs):
        args = tuple(map(str, args))
        self.calls.append((args, kwargs))
        if args[:4] == ("nft", "-j", "list", "tables"):
            value = {"nftables": [] if self.gate is None else [self.gate[0]]}
        elif args[:4] == ("nft", "-j", "list", "table"):
            value = {"nftables": self.gate}
        elif args[0] == "nft":
            script = kwargs["input"]
            assert "delete table" not in script and "policy drop" in script
            owner = script.split('comment "', 1)[1].split('"', 1)[0]
            self.gate = [{"table": {"family": "netdev", "name": TAP + "pending", "comment": owner}},
                {"chain": {"family": "netdev", "table": TAP + "pending", "name": "ingress",
                    "dev": TAP, "type": "filter", "hook": "ingress", "prio": -501, "policy": "drop"}}]
            value = None
        elif args[1:3] == ("link", "set"):
            if "alias" in args:
                self.alias = args[-1]
            else:
                assert args[-1] == "down" and self.gate is not None
                self.up = False
                self.routes = {family: [row for row in rows if row.get("type") == "7"]
                               for family, rows in self.routes.items()}
            value = None
        elif args[2:4] == ("route", "del"):
            family = args[1]
            if not self.routes[family]:
                raise subprocess.CalledProcessError(2, args, stderr="RTNETLINK answers: No such process")
            expected = self.routes[family][0]
            assert self.up and args[4] == expected["dst"] + ("/128" if family == "-6" else "/32")
            for key, value in (("table", expected["table"]), ("proto", expected["protocol"]),
                    ("metric", str(expected["metric"])), ("dev", expected["dev"]), ("src", expected["prefsrc"]),
                    ("scope", "global" if family == "-6" else "link")):
                assert args[args.index(key) + 1] == value
            self.routes[family] = []
            value = None
        elif args[2:4] == ("route", "add"):
            family = args[1]
            assert args[4] == "unreachable" and not self.up and self.gate is not None
            self.routes[family].append({"dst": args[5], "table": args[args.index("table") + 1],
                "protocol": args[args.index("proto") + 1], "type": "7", "flags": [],
                "metric": int(args[args.index("metric") + 1]), **({"dev": "lo"} if family == "-6" else {})})
            value = None
        else:
            assert args[2:4] == ("rule", "del"), args
            assert args[args.index("priority") + 1] == "100"
            assert args[args.index("lookup") + 1] == "61822" and args[-2:] == ("protocol", "242")
            self.rules[args[1]] = []
            value = None
        return SimpleNamespace(stdout=json.dumps(value) if value is not None else "")

    def installed(self):
        stack = contextlib.ExitStack()
        def read(path, *args, **kwargs):
            return self.alias if str(path) == f"/sys/class/net/{TAP}/ifalias" else REAL_READ_TEXT(path, *args, **kwargs)
        stack.enter_context(patch.object(transition.Path, "read_text", read))
        stack.enter_context(patch.object(transition, "rows", self.rows))
        stack.enter_context(patch.object(transition, "command", self.command))
        return stack


class TransitionSelectors(unittest.TestCase):
    def test_all_phases_retire_exact_routes_before_down_and_preserve_closed_projection(self):
        for phase, pending in [(phase, False) for phase in "cafxr"] + [(phase, True) for phase in "ca"]:
            with self.subTest(phase=phase, pending=pending), tempfile.TemporaryDirectory() as temporary:
                state = State(Path(temporary))
                with state.installed():
                    transition.set_transition(state.guest, phase, pending=pending)
                commands = [args for args, _ in state.calls]
                deletions = [index for index, args in enumerate(commands) if args[2:4] == ("route", "del")]
                self.assertEqual(len(deletions), 2)
                closed = pending or phase in "fxr"
                self.assertEqual(state.up, not closed)
                self.assertEqual(state.gate is not None, closed)
                if closed:
                    gate = next(index for index, args in enumerate(commands) if args == ("nft", "-f", "-"))
                    down = next(index for index, args in enumerate(commands) if args[-1] == "down")
                    self.assertLess(gate, min(deletions))
                    self.assertLess(max(deletions), down)
                self.assertEqual([len(state.routes[family]) for family in ("-4", "-6")],
                    [1, 1] if phase == "x" else [1, 0] if phase == "f" else [0, 0])

    def test_foreign_or_missing_initial_projection_never_mutates(self):
        changes = [("dst", "198.19.253.4/24"), ("table", "61823"), ("protocol", "4"),
            ("type", "7"), ("metric", 1), ("scope", "0"), ("dev", "foreign"),
            ("prefsrc", "198.19.253.9"), ("flags", ["linkdown"]), ("pref", "high"),
            ("gateway", "198.19.253.9")]
        changes += [("missing", None), ("alias", "foreign"), ("rule", "foreign"), ("duplicate-route", None), ("duplicate-rule", None)]
        for family in ("-4", "-6"):
            for key, value in changes:
                if family == "-6":
                    value = {"dst": "2001:db8:17::4/64", "scope": "253",
                             "metric": 0, "prefsrc": "2001:db8:17::9"}.get(key, value)
                with self.subTest(family=family, key=key), tempfile.TemporaryDirectory() as temporary:
                    self.reject_initial(Path(temporary), family, key, value)

    def reject_initial(self, root, family, key, value):
        state = State(root)
        if key == "missing":
            state.routes[family] = []
        elif key == "alias":
            state.alias = value
        elif key == "rule":
            state.rules[family][0]["src"] = "2001:db8::/64"
        elif key == "duplicate-route":
            state.routes[family] *= 2
        elif key == "duplicate-rule":
            state.rules[family] *= 2
        else:
            state.routes[family][0][key] = value
        with state.installed(), self.assertRaises(AssertionError):
            transition.set_transition(state.guest, "f")
        self.assertEqual(state.calls, [])

    def test_route_failure_preserves_captured_diagnostic_and_never_suppresses_error(self):
        error = subprocess.CalledProcessError(2, ["ip", "-4", "route", "del"], stderr="RTNETLINK answers: No such process")
        with patch.object(transition, "command", side_effect=error), self.assertRaisesRegex(AssertionError, "No such process"):
            transition.transition_command("ip", "-4", "route", "del")


if __name__ == "__main__":
    unittest.main()
