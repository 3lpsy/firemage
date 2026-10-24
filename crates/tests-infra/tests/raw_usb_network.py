"""Exercise exact ECM identity and failure cleanup without changing host networks."""
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from raw_usb import network


class NetworkIdentity(unittest.TestCase):
    def test_udev_rename_and_namespace_lookup_keep_exact_interface_identity(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            physical = SimpleNamespace(device=root / "device", function=root / "function", ensure_current=Mock())
            physical.function.mkdir()
            configured = "02:00:00:00:23:01"
            address = "06:00:00:00:23:01"
            (physical.function / "host_addr").write_text(configured)
            node = physical.device / "1-1:1.0/net/usb1"
            node.mkdir(parents=True)
            (node / "ifindex").write_text("17")
            (node / "address").write_text(configured)
            renamed = node.with_name("enx020000002301")
            commands = []

            def run(*command):
                commands.append(command)
                if command[0] == "udevadm":
                    node.rename(renamed)
                    (renamed / "address").write_text(address)
                if "show" in command:
                    return json.dumps([{"ifindex": 1, "ifname": "lo"},
                        {"ifindex": 17, "ifname": "hidden-name", "address": address}])
                return ""

            with patch.object(network, "run", side_effect=run):
                interface = network.Interface(physical)
                interface.set("up")
                changed = renamed.with_name("renamed-again")
                renamed.rename(changed)
                interface.set("down")
                interface.set("netns", "1234", namespace="owned")
                self.assertEqual(commands[1], ("ip", "link", "set", "dev", renamed.name, "up"))
                self.assertEqual(commands[2], ("ip", "link", "set", "dev", changed.name, "down"))
                self.assertEqual(commands[-1], ("ip", "-n", "owned", "link", "set", "dev", "hidden-name", "netns", "1234"))
                (changed / "ifindex").write_text("18")
                with self.assertRaisesRegex(AssertionError, "index changed"):
                    interface.set("up")
                (changed / "ifindex").write_text("17")
                (changed / "address").write_text("02:00:00:00:99:99")
                with self.assertRaisesRegex(AssertionError, "identity changed"):
                    interface.set("up")
            physical.ensure_current.assert_called()

    def test_namespace_lookup_rejects_a_reused_index(self):
        interface = network.Interface.__new__(network.Interface)
        interface.physical = SimpleNamespace(ensure_current=Mock())
        interface.index, interface.address = 17, "02:00:00:00:23:01"
        with patch.object(network, "run", return_value=json.dumps([
                {"ifindex": 17, "ifname": "unrelated", "address": "02:00:00:00:23:02"}])):
            with self.assertRaisesRegex(AssertionError, "missing from namespace"):
                interface.hidden("owned")

    def test_command_failure_includes_stderr(self):
        with patch.object(network.subprocess, "run", return_value=SimpleNamespace(
                returncode=1, stdout="", stderr="Cannot find device usb1")):
            with self.assertRaisesRegex(AssertionError, "ip link set dev usb1 up: exit 1: Cannot find device usb1"):
                network.run("ip", "link", "set", "dev", "usb1", "up")


class NetworkCleanup(unittest.TestCase):
    def test_failed_up_still_removes_namespace_without_masking_error(self):
        fixture = SimpleNamespace(report={})
        interface, denied = Mock(), Mock()
        primary = AssertionError("ip up: original stderr")
        interface.set.side_effect = [primary, None]
        with patch.object(network, "Interface", return_value=interface), patch.object(network, "run") as run:
            with self.assertRaises(AssertionError) as caught:
                network.verify(fixture, "guest", "physical", "device", denied)
        self.assertIs(caught.exception, primary)
        denied.assert_not_called()
        self.assertTrue(any(call.args[:3] == ("ip", "netns", "del") for call in run.call_args_list))
        interface.host.assert_called_once_with(returned=True)
        self.assertEqual(fixture.report["network_cleanup_errors"], [])

    def test_both_busy_checks_run_and_namespace_is_removed(self):
        fixture = SimpleNamespace(report={})
        interface, denied = Mock(), Mock()
        with patch.object(network, "Interface", return_value=interface), patch.object(network, "run") as run:
            network.verify(fixture, "guest", "physical", "device", denied)
        self.assertEqual(denied.call_count, 2)
        self.assertTrue(fixture.report["network_up_denied"])
        self.assertTrue(fixture.report["network_hidden_namespace_denied"])
        self.assertEqual(fixture.report["network_cleanup_errors"], [])
        self.assertTrue(any(call.args[:3] == ("ip", "netns", "del") for call in run.call_args_list))
        interface.host.assert_called_once_with(returned=True)

    def test_failed_return_and_delete_do_not_mask_primary_or_skip_host_restore(self):
        fixture = SimpleNamespace(report={})
        interface = Mock()
        primary = AssertionError("hidden device was not denied")
        denied = Mock(side_effect=[None, primary])
        order = []

        def set_interface(*arguments, namespace=None):
            if namespace:
                order.append("return")
                raise RuntimeError("return stderr")
            if arguments == ("down",):
                order.append("down")

        def run(*command):
            if command[:3] == ("ip", "netns", "del"):
                order.append("delete")
                raise RuntimeError("delete stderr")

        interface.set.side_effect = set_interface
        interface.host.side_effect = lambda **_kwargs: order.append("host")
        with patch.object(network, "Interface", return_value=interface), patch.object(network, "run", side_effect=run):
            with self.assertRaises(AssertionError) as caught:
                network.verify(fixture, "guest", "physical", "device", denied)
        self.assertIs(caught.exception, primary)
        self.assertEqual(order[-4:], ["return", "delete", "host", "down"])
        self.assertEqual(fixture.report["network_cleanup_errors"],
                         ["interface return: return stderr", "namespace removal: delete stderr"])
        self.assertIn("return stderr", primary.__notes__[0])


if __name__ == "__main__":
    unittest.main()
