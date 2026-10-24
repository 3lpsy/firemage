"""Exercise pending-fixture listener failure and closed-state checks without host mutations."""
import contextlib
import copy
import errno
import io
import json
import os
from pathlib import Path
import socket
import sqlite3
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import policy_routing_pending as pending
from vm import policy_routing_recovery as recovery
from vm.policy_routing import routing_policy
from routing_fixtures import fixture


def listener(address):
    channel = socket.socket()
    try:
        channel.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        channel.bind(address)
        channel.listen(128)
        return channel
    except BaseException:
        channel.close()
        raise


class PendingRouting(unittest.TestCase):
    def test_real_reserved_listener_blocks_restoration_then_releases_for_refresh(self):
        value = fixture()
        value.gateway4 = "127.0.0.1"
        original = routing_policy(value)
        created, catalogs, events = [], {}, []
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "routing-transitions.json").write_text(json.dumps({"legacy_firewall": ["retained"]}))
            harness = SimpleNamespace(data=root, results=root, server=object())

            class Guest:
                def __init__(self, host, source, name, dual):
                    self.harness, self.fixture, self.name = host, source, name
                    self.vm, self.phase = str(uuid.uuid4()), name.rsplit("-", 1)[1]
                    self.current, self.policy, self.listener, self.closed = {}, None, None, False
                    created.append(self)

                def bind(self):
                    self.listener = listener((value.gateway4, self.policy["tunnels"][-1]["listen_port"]))

                def start(self):
                    self.bind()
                    self.current = {"state": "running", "error": None}
                    events.append((self.phase, "start"))

                def call(self, _action):
                    return {"token": self.vm}

                def ready(self):
                    return None if self.current.get("error") else self.call({})

                def close(self):
                    if self.listener:
                        self.listener.close()
                    self.closed = True
                    events.append((self.phase, "close"))

            def request(method, path, body=None):
                if path == "/v1/egress/policies/routing-catalog":
                    return {"policy": copy.deepcopy(original)}
                guest = created[-1]
                if method == "POST":
                    self.assertEqual(path, "/v1/egress/policies")
                    identifier = f"pending-{guest.phase}"
                    catalogs[identifier] = copy.deepcopy(body["policy"])
                    return {"id": identifier}
                if method == "PUT":
                    self.assertEqual(path, f"/v1/vms/{guest.vm}/egress-policy")
                    guest.policy = catalogs[body["policy_id"]]
                    self.assertEqual(guest.policy["http"], original["http"])
                    self.assertEqual(guest.policy["tunnels"][:-1], original["tunnels"])
                    events.append((guest.phase, "catalog"))
                    return {}
                if method == "DELETE":
                    del catalogs[path.rsplit("/", 1)[1]]
                    return {}
                self.assertEqual(path, f"/v1/vms/{guest.vm}")
                return guest.current

            def stop_server():
                for guest in created:
                    if not guest.closed and guest.listener:
                        guest.listener.close()
                        guest.listener = None
                harness.server = None

            def start_server():
                guest = created[-1]
                marker = root / "egress-pending" / guest.vm
                self.assertTrue(marker.is_file())
                self.assertEqual(marker.stat().st_mode & 0o777, 0o600)
                if guest.phase == "c":
                    (root / "catalog-updates" / guest.vm).unlink()
                try:
                    guest.bind()
                except OSError as error:
                    self.assertEqual(error.errno, errno.EADDRINUSE)
                    guest.current["error"] = "VM egress recovery failed: listener address in use"
                    events.append((guest.phase, "blocked"))
                else:
                    self.fail("actual listening blocker did not reject policy restoration")
                harness.server = object()

            def action(vm, operation):
                guest = next(item for item in created if item.vm == vm)
                self.assertEqual(operation, "refresh")
                guest.bind()
                guest.current["error"] = None
                (root / "egress-pending" / vm).unlink()
                events.append((guest.phase, "refresh"))

            def probe(guest):
                self.assertEqual(guest.listener.getsockopt(socket.SOL_SOCKET, socket.SO_ACCEPTCONN), 1)
                self.assertEqual(guest.policy["http"], original["http"])
                events.append((guest.phase, "probe"))

            def journal(_host, identifier, _api):
                directory = root / "catalog-updates"
                directory.mkdir(exist_ok=True)
                path = directory / identifier
                path.write_text("current projection")
                return path

            harness.request, harness.action = request, action
            harness.stop_server, harness.start_server = stop_server, start_server
            routing = SimpleNamespace(assert_guest=lambda guest: events.append((guest.phase, "routes")))
            try:
                with patch.object(pending, "Guest", Guest), \
                        patch.object(pending, "socket_process", return_value=12345), \
                        patch.object(pending, "catalog_journal", side_effect=journal), \
                        patch.object(pending, "set_transition", return_value="owned-drop-gate") as transition, \
                        patch.object(pending, "closed_gate", return_value=True), \
                        contextlib.redirect_stdout(io.StringIO()):
                    pending.verify(harness, value, routing, probe, "routing-catalog")
                self.assertEqual([(call.args[1], call.kwargs) for call in transition.call_args_list],
                                 [(phase, {"pending": True}) for phase in "ca"])
                self.assertFalse(catalogs)
                self.assertEqual([guest.phase for guest in created], list("ca"))
                for phase in "ca":
                    self.assertLess(events.index((phase, "catalog")), events.index((phase, "start")))
                    self.assertLess(events.index((phase, "blocked")), events.index((phase, "refresh")))
                    self.assertEqual(events.count((phase, "probe")), 2)
                    self.assertIn((phase, "close"), events)
                report = json.loads((root / "routing-transitions.json").read_text())
                self.assertEqual(report["legacy_firewall"], ["retained"])
                for proof in report["pending_barriers"]:
                    self.assertTrue(all(proof[key] for key in (
                        "same_live_process", "marker_retained", "closed_gate", "control_blocked",
                        "blocker_preserved", "policy_restored", "marker_cleared")))
                    self.assertEqual(proof["journal_written"], proof["phase"] == "c")
                    self.assertEqual(proof["journal_retired"], proof["phase"] == "c")
            finally:
                for guest in created:
                    guest.close()

    def test_closed_gate_rejects_foreign_authority_and_inexact_routes(self):
        tap, owner = "fmproof", "fmvm1|proof|1:2|61822|100"
        gate = [{"table": {"family": "netdev", "name": tap + "pending", "handle": 1, "comment": owner}},
                {"chain": {"family": "netdev", "table": tap + "pending", "name": "ingress",
                           "handle": 2, "dev": tap, "type": "filter", "hook": "ingress", "prio": -501, "policy": "drop"}}]
        harness = SimpleNamespace(route_table=61822)
        guest = SimpleNamespace(attachment={"address": "192.0.2.2", "address6": "2001:db8:3::2"})
        routes = [{"type": "7", "dst": "192.0.2.2", "protocol": "242", "flags": []},
                  {"type": "7", "dst": "2001:db8:3::2", "dev": "lo", "protocol": "242",
                   "metric": 1024, "flags": [], "pref": "medium"}]

        def rows(*args):
            return [{"flags": []}] if args[0] == "link" else [routes[int(args[0] == "-6")]]

        def check():
            with patch.object(recovery, "command", return_value=SimpleNamespace(stdout=json.dumps({"nftables": gate}))), \
                    patch.object(recovery, "rows", side_effect=rows), \
                    patch.object(pending, "rows", side_effect=rows):
                return pending.closed_gate(harness, guest, tap, owner)

        self.assertTrue(check())
        mutations = [(gate[0]["table"], "comment", "foreign"),
                     (gate[1]["chain"], "policy", "accept"),
                     (gate[1]["chain"], "dev", "foreign"),
                     (gate[1]["chain"], "prio", -500),
                     (routes[0], "dst", "192.0.2.2/24"),
                     (routes[0], "protocol", "4"),
                     (routes[1], "dev", "foreign"),
                     (routes[1], "type", "unicast"),
                     (routes[1], "metric", 0)]
        for item, key, value in mutations:
            with self.subTest(key=key, value=value):
                before = item[key]
                item[key] = value
                with self.assertRaises(AssertionError):
                    check()
                item[key] = before
        for key in ("dev", "prefsrc", "gateway"):
            routes[0][key] = "foreign"
            with self.assertRaises(AssertionError):
                check()
            del routes[0][key]
        routes[0]["dev"] = "lo"
        with self.assertRaises(AssertionError):
            check()
        del routes[0]["dev"]
        gate.append({"rule": {"family": "netdev", "table": tap + "pending", "expr": [{"accept": None}]}})
        with self.assertRaises(AssertionError):
            check()

    def test_catalog_journal_validates_saved_current_process_and_network_owner(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            harness = SimpleNamespace(data=root)
            vm, owner, network = (str(uuid.uuid4()) for _ in range(3))
            pid = os.getpid()
            fields = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()
            boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
            start = f"{boot}:{fields[19]}"
            network_spec = {"name": "proof", "subnet": "192.0.2.0/24", "gateway": "192.0.2.1",
                            "policy": {"mode": "firemage-only"}}
            with contextlib.closing(sqlite3.connect(root / "firemage.db")) as database, database:
                database.execute("CREATE TABLE vms(id TEXT,owner_id TEXT,pid INTEGER,process_start TEXT,spec TEXT)")
                database.execute("CREATE TABLE networks(id TEXT,owner_id TEXT,spec TEXT)")
                database.execute("INSERT INTO vms VALUES(?,?,?,?,?)", (vm, owner, pid, start,
                    json.dumps({"network": {"network": network}})))
                database.execute("INSERT INTO networks VALUES(?,?,?)", (network, owner, json.dumps(network_spec)))
            with patch.object(pending, "socket_process", return_value=pid):
                path = pending.catalog_journal(harness, vm, root / "api.sock")
            update = json.loads(path.read_text())
            self.assertEqual(path.name, update["operation"])
            self.assertEqual(update["version"], 1)
            self.assertEqual(update["kind"], "network")
            self.assertEqual(update["resource"], network)
            self.assertEqual(update["owner"], owner)
            self.assertEqual(update["vms"], [{"id": vm, "pid": pid, "start": start}])
            self.assertEqual(update["before"], update["after"])
            self.assertEqual(len(update["after"]), 64)
            self.assertIsNone(update["error"])
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(list(path.parent.glob(".update-*")), [])
            with patch.object(pending, "socket_process", return_value=pid + 1), self.assertRaises(AssertionError):
                pending.catalog_journal(harness, vm, root / "api.sock")
            with contextlib.closing(sqlite3.connect(root / "firemage.db")) as database, database:
                database.execute("UPDATE vms SET process_start=? WHERE id=?", ("stale", vm))
            with patch.object(pending, "socket_process", return_value=pid), self.assertRaises(AssertionError):
                pending.catalog_journal(harness, vm, root / "api.sock")
            with contextlib.closing(sqlite3.connect(root / "firemage.db")) as database, database:
                database.execute("UPDATE vms SET process_start=? WHERE id=?", (start, vm))
                database.execute("UPDATE networks SET owner_id=? WHERE id=?", (str(uuid.uuid4()), network))
            with patch.object(pending, "socket_process", return_value=pid), self.assertRaises(AssertionError):
                pending.catalog_journal(harness, vm, root / "api.sock")
            self.assertEqual(list(path.parent.iterdir()), [path])


if __name__ == "__main__":
    unittest.main()
