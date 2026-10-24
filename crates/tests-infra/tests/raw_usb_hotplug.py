"""Unavailable observations must fail before desired grants or device authority change."""
import copy
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from raw_usb import hotplug


class GrantRejection(unittest.TestCase):
    def check(self, *, status=400, message="device observation is unavailable; refresh before granting access",
              changed=None, lease=False, attached=False):
        before = {"revision": 7, "desired": {"grants": [], "recording": False},
                  "endpoints": {"usbmuxd": None, "bluetooth": None}, "active_connections": 0}
        after = copy.deepcopy(before)
        if changed:
            after.update(changed)
        guest = SimpleNamespace(vm="test-vm", harness=SimpleNamespace(token="test-token"),
            status=Mock(side_effect=[before, after]), call=Mock(side_effect=[
                {"devices": []}, {"devices": [{"serial": "test-serial"}] if attached else []}]))
        with patch.object(hotplug, "journal", side_effect=[[], ["unexpected-lease"] if lease else []]), \
             patch.object(hotplug, "response", return_value=(status, {}, json.dumps({"error": message}).encode())) as response:
            hotplug.reject_unavailable(guest, {"id": "test-device"}, "test-serial")
        arguments = response.call_args.kwargs
        self.assertEqual((arguments["method"], arguments["token"]), ("PUT", "test-token"))
        self.assertEqual(arguments["body"]["revision"], 7)
        self.assertFalse(arguments["body"]["desired"]["recording"])
        grant = arguments["body"]["desired"]["grants"][0]
        self.assertEqual((grant["device"], grant["access"]), ("test-device", "raw-usb"))

    def test_http_rejection_leaves_configuration_and_authority_unchanged(self):
        self.check()

    def test_success_or_unrelated_bad_request_cannot_count_as_observation_rejection(self):
        for arguments in ({"status": 200}, {"message": "revision conflict"}, {"status": 500}):
            with self.subTest(arguments=arguments), self.assertRaises(AssertionError):
                self.check(**arguments)

    def test_mutated_configuration_or_new_authority_fails_the_fixture(self):
        for arguments in ({"changed": {"revision": 8}}, {"changed": {"desired": {"grants": ["added"]}}},
                          {"changed": {"endpoints": {"usbmuxd": 23456, "bluetooth": None}}},
                          {"changed": {"active_connections": 1}}, {"lease": True}, {"attached": True}):
            with self.subTest(arguments=arguments), self.assertRaises(AssertionError):
                self.check(**arguments)

    def test_ambiguity_and_replug_both_use_atomic_rejection_check(self):
        first = SimpleNamespace(serial="duplicate-serial", verify_restored=Mock(return_value=True))
        duplicate = Mock(cleanup_errors=[])
        duplicate.verify_restored.return_value = True
        duplicate.__exit__ = Mock()
        old = [{"id": str(index), "identity": {"serial": first.serial}, "lifetime": "temporary"} for index in (1, 2)]
        fresh = [{**item, "id": "new-" + item["id"]} for item in old]
        fixture = SimpleNamespace(gadget=Mock(return_value=duplicate), gadgets=[duplicate], report={},
            inventory=Mock(side_effect=[{"observations": old}, {"observations": fresh}]),
            enroll_observation=Mock(return_value={"id": "temporary"}),
            harness=SimpleNamespace(request=Mock(return_value={"state": "expired"})))
        guest = object()
        with patch.object(hotplug, "reject_unavailable") as reject, \
             patch.object(hotplug, "unplug") as unplug, patch.object(hotplug, "replug") as replug:
            hotplug.ambiguous(fixture, guest, first, {"id": "durable"})
        self.assertEqual([call.args[1]["id"] for call in reject.call_args_list], ["durable", "temporary"])
        self.assertEqual(unplug.call_count, 2)
        self.assertEqual(replug.call_count, 2)
        self.assertTrue(fixture.report["unavailable_grants_rejected_atomically"])
        self.assertEqual(fixture.gadgets, [])

    def test_failed_duplicate_teardown_is_retained_for_outer_cleanup(self):
        duplicate = Mock(cleanup_errors=["device still busy"])
        duplicate.__exit__ = Mock()
        fixture = SimpleNamespace(gadget=Mock(return_value=duplicate), gadgets=[duplicate], report={})
        primary = AssertionError("observation failed")
        with patch.object(hotplug, "wait_for", side_effect=primary):
            with self.assertRaises(AssertionError) as caught:
                hotplug.ambiguous(fixture, object(), SimpleNamespace(serial="duplicate"), {})
        self.assertIs(caught.exception, primary)
        self.assertEqual(fixture.gadgets, [duplicate])
        self.assertEqual(fixture.report["duplicate_cleanup_errors"], ["device still busy"])
        self.assertIs(duplicate.__exit__.call_args.args[1], primary)


if __name__ == "__main__":
    unittest.main()
