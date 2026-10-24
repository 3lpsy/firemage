"""Check routed-probe authority before a transition fixture can start a guest."""
import contextlib
import copy
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm.ipv6_fixture import Fixture
from vm import policy_routing, policy_routing_cancellation, policy_routing_recovery


def fixture():
    value = SimpleNamespace(host4="192.0.2.10", host6="2001:db8:1::1",
                            origin6="2001:db8:2::2", port=18080, tls_port=18443,
                            echo_port=18081, cert={"ca": MagicMock(read_text=lambda: "fixture-ca")})
    value.policy = lambda: Fixture.policy(value)
    return value


def catalog_policy(value):
    policy = value.policy()
    originals = copy.deepcopy(policy["http"]["rules"])
    for rule in originals:
        if rule["host"] == value.host6:
            policy["http"]["rules"].append({**rule, "host": value.origin6,
                                            "allowed_ips": [f"{value.origin6}/128"]})
    return policy


class RoutingTransitions(unittest.TestCase):
    def test_routed_policy_preserves_default_limits_and_exact_origin_authority(self):
        value = fixture()
        original = value.policy()
        policy = policy_routing.routing_policy(value)
        self.assertEqual(value.policy(), original)
        self.assertEqual(policy["tunnels"], original["tunnels"])
        self.assertEqual(policy["http"]["upstream_ca_pem"], original["http"]["upstream_ca_pem"])
        self.assertEqual(policy["http"]["rules"][:len(original["http"]["rules"])],
                         original["http"]["rules"])
        additions = policy["http"]["rules"][len(original["http"]["rules"]):]
        self.assertEqual(len(additions), 2)
        for added, base in zip(additions, [rule for rule in original["http"]["rules"]
                                          if rule["host"] == value.host6]):
            self.assertEqual(added, {**base, "host": value.origin6,
                                     "allowed_ips": [f"{value.origin6}/128"]})
        self.assertEqual({rule["host"] for rule in policy["http"]["rules"]},
                         {value.host4, value.host6, value.origin6})
        self.assertNotIn("2001:db8:2::99", {rule["host"] for rule in policy["http"]["rules"]})

    def test_every_transition_applies_routed_catalog_before_start(self):
        value = fixture()
        catalog = catalog_policy(value)
        created, events = [], []
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            harness = SimpleNamespace(data=root, results=root, server=object(),
                                      route_table=61822, rule_priority=100)

            class Guest:
                def __init__(self, host, source, name, dual):
                    self.harness, self.fixture, self.name = host, source, name
                    self.vm = str(uuid.uuid4())
                    self.attachment = {"address": "192.0.2.2", "address6": "2001:db8:3::2"}
                    self.policy, self.policy_id = source.policy(), None
                    self.phase = name.rsplit("-", 1)[1]
                    created.append(self)

                def start(self):
                    assert self.policy_id == "routing-catalog", f"{self.name}: catalog missing before Start"
                    events.append((self.phase, "start"))

                def call(self, _action):
                    return {"token": self.vm}

                def ready(self):
                    return self.call({"kind": "identity"})

                def close(self):
                    events.append((self.phase, "close"))

            def request(method, path, body=None):
                if method == "PUT":
                    self.assertTrue(path.endswith("/egress-policy"), path)
                    guest = next(item for item in created if item.vm in path)
                    self.assertEqual(body, {"policy_id": "routing-catalog"})
                    guest.policy_id, guest.policy = body["policy_id"], copy.deepcopy(catalog)
                    events.append((guest.phase, "policy"))
                    return {}
                self.assertEqual(method, "GET")
                guest = next(item for item in created if item.vm in path)
                return {"state": "running", "error": "fixture gate closed" if guest.phase == "r" else None}

            def action(vm, operation):
                self.assertIn(operation, ("refresh", "stop"))
                guest = next(item for item in created if item.vm == vm)
                events.append((guest.phase, operation))

            def server_start():
                harness.server = object()

            def server_stop():
                harness.server = None

            def probe(guest):
                rules = [rule for rule in guest.policy["http"]["rules"]
                         if rule["host"] == value.origin6 and rule["scheme"] == "http"]
                self.assertEqual(len(rules), 1)
                self.assertEqual(rules[0]["allowed_ips"], [f"{value.origin6}/128"])
                self.assertEqual(rules[0]["port"], value.port)
                self.assertEqual(rules[0]["methods"], ["GET"])
                self.assertEqual(rules[0]["path_prefix"], "/allowed")
                self.assertEqual(rules[0]["headers"], {
                    "Authorization": {"secret": "ipv6-egress-key", "prefix": "Bearer "}})
                events.append((guest.phase, "probe"))

            harness.request, harness.action = request, action
            harness.start_server, harness.stop_server = server_start, server_stop
            routing = SimpleNamespace(assert_guest=lambda guest: events.append((guest.phase, "routes")))
            with patch.object(policy_routing_recovery, "Guest", Guest), \
                    patch.object(policy_routing_recovery, "set_transition"), \
                    patch.object(policy_routing_recovery, "socket_process", return_value=12345), \
                    patch.object(policy_routing_recovery, "rows", side_effect=lambda *args:
                                 [{"flags": [] if created[-1].phase == "r" else ["UP"]}]
                                 if args[0] == "link" else []), \
                    patch.object(policy_routing_recovery, "final_shared_cleanup") as final, \
                    patch.object(policy_routing_cancellation, "verify") as cancel, \
                    contextlib.redirect_stdout(io.StringIO()):
                policy_routing_recovery.verify(harness, value, routing, [], probe, "routing-catalog")
            cancel.assert_not_called()
            final.assert_called_once()
            self.assertEqual([guest.phase for guest in created], list("cafxr"))
            for phase in "cafxr":
                self.assertLess(events.index((phase, "policy")), events.index((phase, "start")))
                self.assertIn((phase, "stop"), events)
                self.assertIn((phase, "close"), events)
                self.assertEqual((phase, "probe") in events, phase != "r")
            report = json.loads((root / "routing-transitions.json").read_text())
            self.assertEqual([item["phase"] for item in report["transitions"]], list("cafxr"))


if __name__ == "__main__":
    unittest.main()
