"""Exercise guest boot and failure fixtures without KVM or host mounts."""
import copy
import errno
import http.server
import importlib.util
import json
import os
from pathlib import Path
import pty
import select
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
from types import SimpleNamespace
import unittest
import urllib.request
from unittest.mock import MagicMock, patch

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts" / "vm"
sys.path.insert(0, str(SCRIPTS.parent))
from vm.cli_attach import HELPER, kill_terminal_helper_command
from vm import guest_files, ipv6, ipv6_management, ipv6_recovery, ipv6_snapshot
from vm import hardware, hardware_fixture, hardware_snapshot
from vm import hardware_bluetooth_security, hardware_guest
from vm.hardware_vm import Guest
from vm.hardware_guest import mux_request
from vm.hardware_usb_cases import ensure_denials_stayed_local
from vm.policy_routing_capabilities import provision_directory
from vm.policy_routing_operator import Operator
from vm import policy_routing
from vm import policy_routing_legacy, ipv6_security
from vm.hardware_usbmux import Fixture as UsbFixture, UDIDS
from usbip import gadget as usbip_gadget
from fixture_runtime import make_fixture

# Stubbed shell runs only guard against hangs; their bounds are asserted from recorded events,
# so a loaded runner gets generous wall time.
HANG_GUARD = 30

spec = importlib.util.spec_from_file_location("vm_fixture", SCRIPTS / "fixture.py")
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def execute_init(root, *, ready=False, freezer=False, required=False, legacy=False):
    seed = root / "input"
    config = seed / "firemage"
    config.mkdir(parents=True)
    state = root / "control"
    state.mkdir()
    (root / "boot-id").write_text("current-boot\n")
    (root / "mounts").write_text("sysfs /sys sysfs rw 0 0\ndevtmpfs /dev devtmpfs rw 0 0\n")
    (config / ("mounts.json" if legacy else "control.json")).write_text("{}")
    if required:
        (config / "control-required").touch()
    (state / "ready").write_text("current-boot\n" if ready else "previous-boot\n")
    if freezer:
        (state / "freezer").touch()
    (seed / "user-data").write_text("printf 'userdata\\n' >> \"$EVENTS\"\n")
    (seed / "run.sh").write_text("printf 'workload\\n' >> \"$EVENTS\"\n")
    (config / "mount-workload.sh").write_text(
        'shift\n/bin/sh "$INPUT/user-data"\nexec "$@"\n')
    helper = root / "firemage-guest"
    helper.write_text('#!/bin/sh\n[ "$1" = --workload ] || exit 31\n'
                      'printf "managed\\n" >> "$EVENTS"\nshift\nexec "$@"\n')
    helper.chmod(0o700)
    bin_dir = root / "bin"
    bin_dir.mkdir()
    for name, body in {
        "mount": "exit 0", "sync": "exit 0",
        "sleep": 'printf "wait\\n" >> "$WAITS"',
        "reboot": 'printf "reboot\\n" >> "$EVENTS"',
    }.items():
        path = bin_dir / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o700)
    script = (SCRIPTS / "init.sh").read_text()
    for original, replacement in {
        "/firemage/input": seed, "/firemage/output": root / "output",
        "/run/firemage-control": state, "/proc/mounts": root / "mounts",
        "/proc/sys/kernel/random/boot_id": root / "boot-id",
        "/usr/local/bin/firemage-guest": helper,
    }.items():
        script = script.replace(original, str(replacement))
    script = script.replace("while :; do sleep 3600; done", 'exit "$status"')
    init = root / "init.sh"
    init.write_text(script)
    return subprocess.run(["/bin/sh", str(init)], capture_output=True, text=True, timeout=HANG_GUARD,
                          env={**os.environ, "PATH": f"{bin_dir}:/usr/bin:/bin", "INPUT": str(seed),
                               "EVENTS": str(root / "events"), "WAITS": str(root / "waits")})


class ManagementFiles(unittest.TestCase):
    def test_ready_requires_successful_binary_write_and_guest_sync(self):
        for failure in (None, "mkdir", "write", "sync"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                output = root / "firemage" / "output"
                binary = root / "bin"
                binary.mkdir()
                (binary / "stty").write_text("#!/bin/sh\nexit 0\n")
                (binary / "sync").write_text(
                    '#!/bin/sh\ntest -s "$PAYLOAD" || exit 29\nprintf "sync\n" >> "$EVENTS"\nexit "$SYNC_STATUS"\n')
                for executable in binary.iterdir():
                    executable.chmod(0o700)
                if failure in (None, "sync"):
                    output.mkdir(parents=True)
                elif failure == "mkdir":
                    (root / "firemage").touch()
                elif failure == "write":
                    (output / "payload.bin").mkdir(parents=True)
                command = ipv6_management.WRITE_PAYLOAD.replace("/firemage/output", str(output))
                result = subprocess.run(["/bin/sh", "-c", command], capture_output=True, text=True,
                    timeout=HANG_GUARD, env={**os.environ, "PATH": f"{binary}:/usr/bin:/bin",
                        "PAYLOAD": str(output / "payload.bin"), "EVENTS": str(root / "events"),
                        "SYNC_STATUS": "1" if failure == "sync" else "0"})
                self.assertEqual("management-ready" in result.stdout, failure is None, result)
                self.assertEqual((root / "events").exists(), failure in (None, "sync"))
                self.assertIn("management-done", result.stdout)
                if failure in (None, "sync"):
                    self.assertEqual((output / "payload.bin").read_bytes(), b"\x00IPv6\xfffile\n")

    def test_missing_or_duplicate_directory_entry_reports_inode_and_contents(self):
        for entries in ([], [{"name": "other", "inode": 3}],
                        [{"name": "firemage", "inode": 3}, {"name": "firemage", "inode": 4}]):
            directory = {"inode": 2, "entries": entries}
            with self.subTest(entries=entries), self.assertRaises(AssertionError) as raised:
                guest_files.named_entry(directory, "firemage")
            self.assertEqual(raised.exception.args[0], {"expected": "firemage", "directory": directory})
        entry = {"name": "firemage", "inode": 3}
        self.assertIs(guest_files.named_entry({"inode": 2, "entries": [entry]}, "firemage"), entry)


class CapabilityFixturePermissions(unittest.TestCase):
    def test_cross_uid_inputs_remain_accessible_under_private_ci_umask(self):
        previous = os.umask(0o077)
        try:
            with tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                protected = directory / "coordination"
                provision_directory(protected)
                with patch("vm.policy_routing_operator.os.chown"):
                    operator = Operator(directory / "firemage", directory, {})
                    data = operator.data()
                self.assertEqual(stat.S_IMODE(protected.stat().st_mode), 0o755)
                self.assertEqual(protected.stat().st_uid, os.geteuid())
                self.assertEqual(stat.S_IMODE(operator.config.stat().st_mode), 0o644)
                self.assertEqual(stat.S_IMODE(operator.data_root.stat().st_mode), 0o700)
                self.assertEqual(stat.S_IMODE(data.stat().st_mode), 0o700)
        finally:
            os.umask(previous)


class PolicyRoutingPreservation(unittest.TestCase):
    def test_ipv6_security_observes_owned_routes_in_every_table(self):
        guest = SimpleNamespace(vm="01234567-89ab-cdef-0123-456789abcdef",
            attachment={"address6": "fd70::2"}, harness=SimpleNamespace(route_table=61822))
        owned = {"dst": "fd70::2", "table": 61822, "protocol": "242", "dev": "fm0123456789"}
        kernel = {"dst": "fe80::/64", "table": 254, "protocol": "2"}
        with patch.object(ipv6_security, "command", side_effect=[
                SimpleNamespace(stdout=json.dumps([owned, kernel])),
                SimpleNamespace(stdout=json.dumps([kernel, owned])),
                SimpleNamespace(stdout=json.dumps([owned, {**kernel, "metric": 4096}]))]) as run:
            before = ipv6_security.route_snapshot(guest)
            self.assertEqual(ipv6_security.route_snapshot(guest), before)
            self.assertNotEqual(ipv6_security.route_snapshot(guest), before)
        self.assertEqual(run.call_args_list[0].args,
            ("ip", "-j", "-N", "-6", "route", "show", "table", "all", "dev", "fm0123456789"))
        for rows in ([], [kernel], [{**owned, "table": 254}],
                     [{**owned, "dst": "fd70::/64"}], [{**owned, "protocol": "3"}]):
            with self.subTest(rows=rows), patch.object(ipv6_security, "command",
                    return_value=SimpleNamespace(stdout=json.dumps(rows))):
                with self.assertRaisesRegex(AssertionError, "managed IPv6 route missing"):
                    ipv6_security.route_snapshot(guest)

    def test_legacy_firewall_capture_preserves_existing_proofs_and_bounds_failures(self):
        with tempfile.TemporaryDirectory() as temporary:
            harness = SimpleNamespace(results=Path(temporary))
            path = harness.results / "routing-transitions.json"
            path.write_text(json.dumps({"existing-proof": True}))
            results = [SimpleNamespace(returncode=0, stdout="x" * 70000, stderr=""),
                       OSError("nft unavailable"),
                       SimpleNamespace(returncode=0, stdout="icmp rules", stderr=""),
                       SimpleNamespace(returncode=1, stdout="", stderr="pending absent")]
            with patch.object(policy_routing_legacy.subprocess, "run", side_effect=results) as run:
                policy_routing_legacy.record_firewall(harness, "proof", False, "after-server-stop")
            self.assertEqual(run.call_count, 4)
            self.assertEqual([call.args[0][-2:] for call in run.call_args_list],
                             [["netdev", "proof"], ["inet", "proofservices"],
                              ["inet", "prooficmp"], ["netdev", "proofpending"]])
            report = json.loads(path.read_text())
            self.assertTrue(report["existing-proof"])
            proof = report["legacy_firewall"][0]
            self.assertEqual((proof["tagged"], proof["stage"]), (False, "after-server-stop"))
            self.assertEqual(len(proof["tables"]["netdev proof"]["stdout"]), 65536)
            self.assertTrue(proof["tables"]["netdev proof"]["truncated"])
            self.assertEqual(proof["tables"]["inet proofservices"], {"error": "nft unavailable"})
            self.assertEqual(proof["tables"]["netdev proofpending"]["exit"], 1)

    def fixture(self, directory):
        harness = SimpleNamespace(results=directory, route_table=61822, rule_priority=100)
        routing = policy_routing.PolicyRouting(harness, None)
        baseline = [{"priority": 0, "src": "all", "table": "255"},
                    {"priority": 5270, "src": "all", "table": "52999", "protocol": "4"},
                    {"priority": 32766, "src": "all", "table": "254"}]
        rules = {family: copy.deepcopy(baseline) for family in ("-4", "-6")}
        routes = {family: [{"dst": "foreign-prefix", "table": "52999", "dev": "fixture-link"}]
                  for family in ("-4", "-6")}

        def rows(family, kind, operation, *arguments):
            self.assertEqual(operation, "show")
            if kind == "rule":
                self.assertEqual(arguments, ())
                return copy.deepcopy(rules[family])
            if kind == "route" and arguments == ("table", "61822"):
                return []
            self.assertEqual((kind, arguments), ("route", ("table", "52999")))
            return copy.deepcopy(routes[family])

        owned = {"priority": 100, "src": "all", "table": "61822", "protocol": "242"}
        return routing, rules, routes, rows, owned

    def test_active_snapshot_allows_only_one_exact_unconditional_owned_rule(self):
        with tempfile.TemporaryDirectory() as temporary:
            routing, rules, routes, rows, owned = self.fixture(Path(temporary))
            with patch.object(policy_routing, "rows", side_effect=rows):
                routing.before = routing.snapshot()
                for family in ("-4", "-6"):
                    rules[family].insert(1, copy.deepcopy(owned))
                rules["-6"][1].update(table=61822, protocol=242)
                self.assertEqual(routing.snapshot(include_managed=False), routing.before)
                self.assertNotEqual(routing.snapshot(), routing.before)
                rules["-4"].append(copy.deepcopy(owned))
                self.assertNotEqual(routing.snapshot(include_managed=False), routing.before)

    def test_foreign_changes_and_owned_selector_action_changes_remain_visible(self):
        for change in ({"priority": 101}, {"src": "198.18.1.2/32"}, {"table": "61823"},
                       {"protocol": "4"}, {"dst": "all"}, {"fwmark": "0x100"},
                       {"iif": "fixture-link"}, {"action": "unreachable"}, {"goto": 5270}):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as temporary:
                routing, rules, routes, rows, owned = self.fixture(Path(temporary))
                with patch.object(policy_routing, "rows", side_effect=rows):
                    routing.before = routing.snapshot()
                    rules["-4"].insert(1, {**owned, **change})
                    self.assertNotEqual(routing.snapshot(include_managed=False), routing.before)
        with tempfile.TemporaryDirectory() as temporary:
            routing, rules, routes, rows, owned = self.fixture(Path(temporary))
            with patch.object(policy_routing, "rows", side_effect=rows):
                routing.before = routing.snapshot()
                rules["-4"][1]["protocol"] = "5"
                self.assertNotEqual(routing.snapshot(include_managed=False), routing.before)
                rules["-4"][1]["protocol"] = "4"
                routes["-6"][0]["dev"] = "other-link"
                self.assertNotEqual(routing.snapshot(include_managed=False), routing.before)

    def test_final_cleanup_retains_full_rule_snapshot_and_detects_owned_leak(self):
        for failed in (False, True):
            with self.subTest(failed=failed), tempfile.TemporaryDirectory() as temporary:
                routing, rules, routes, rows, owned = self.fixture(Path(temporary))
                with patch.object(policy_routing, "rows", side_effect=rows):
                    routing.before = routing.snapshot()
                    rules["-4"].insert(1, owned)
                    failure = AssertionError("guest fixture failed") if failed else None
                    if failed:
                        routing.__exit__(AssertionError, failure, None)
                        self.assertIn("competing policy changed", failure.__notes__[0])
                    else:
                        with self.assertRaisesRegex(AssertionError, "owned family rule leaked"):
                            routing.__exit__(None, None, None)
                report = json.loads((Path(temporary) / "policy-routing.json").read_text())
                self.assertIn(owned, report["competing_policy_after"]["-4"]["rules"])
                expected = ["competing policy changed"] + ([] if failed else ["owned family rule leaked"])
                self.assertEqual(report["cleanup_problems"], expected)


class SnapshotNeighbors(unittest.TestCase):
    def fixture(self, dual):
        guest = SimpleNamespace(attachment={"address": "198.18.0.2"} if dual else {},
                                fixture=SimpleNamespace(gateway4="198.18.0.1", gateway6="fd12::1"),
                                call=MagicMock(return_value={"ok": True, "value": "initial"}))
        neighbors = [{"address": "fd12::1", "state": 128, "mac": "02:00:00:00:00:01"}]
        if dual:
            neighbors.append({"address": "198.18.0.1", "state": 128, "mac": "02:00:00:00:00:01"})
        return guest, {"token": "same-workload", "network": {"neighbors": neighbors}}

    def test_incidental_cache_entries_and_netlink_order_are_not_snapshot_identity(self):
        for dual in (False, True):
            with self.subTest(dual=dual):
                guest, before = self.fixture(dual)
                before["network"]["neighbors"].append(
                    {"address": "ff02::16", "state": 64, "mac": "33:33:00:00:00:16"})
                restored = copy.deepcopy(before)
                restored["network"]["neighbors"].pop()
                restored["network"]["neighbors"].reverse()
                restored["network"]["neighbors"].append(
                    {"address": "fd12::99", "state": 4, "mac": "02:00:00:00:00:99"})
                with patch.object(ipv6_snapshot, "identity", return_value=restored):
                    ipv6_snapshot.restored_identity(guest, before)
                self.assertEqual(guest.call.call_count, int(dual))

    def test_each_gateway_must_remain_unique_permanent_and_bound_to_its_saved_mac(self):
        for dual in (False, True):
            for index in range(2 if dual else 1):
                for change in ("mac", "state", "missing", "duplicate", "token"):
                    with self.subTest(dual=dual, index=index, change=change):
                        guest, before = self.fixture(dual)
                        restored = copy.deepcopy(before)
                        rows = restored["network"]["neighbors"]
                        if change == "mac":
                            rows[index]["mac"] = "02:00:00:00:00:aa"
                        elif change == "state":
                            rows[index]["state"] = 4
                        elif change == "missing":
                            rows.pop(index)
                        elif change == "duplicate":
                            rows.append(copy.deepcopy(rows[index]))
                        else:
                            restored["token"] = "rebooted-workload"
                        with patch.object(ipv6_snapshot, "identity", return_value=restored):
                            with self.assertRaises(AssertionError) as raised:
                                ipv6_snapshot.restored_identity(guest, before)
                        evidence = raised.exception.__notes__[-1]
                        self.assertIn('"before":', evidence)
                        self.assertIn('"after":', evidence)
                        self.assertIn('"neighbors":', evidence)
                        guest.call.assert_not_called()


class SnapshotCleanup(unittest.TestCase):
    def test_hardware_restore_failure_survives_every_target_cleanup_failure(self):
        primary = AssertionError("hardware restore failed")
        attempted = []
        original = {"name": "source", "network": {"address": "198.19.1.2"}}
        harness = MagicMock()

        def request(method, path, body=None):
            attempted.append((method, path))
            if method == "GET":
                return {"spec": original} if path == "/v1/vms/source" else {"address": "198.19.1.3"}
            if (method, path) == ("POST", "/v1/vms"):
                return {"id": "target"}
            if (method, path) == ("POST", "/v1/service-maps"):
                return {"id": "service", "revision": 2}
            if path.endswith("/snapshots/restore"):
                raise primary
            if method == "DELETE" or (method == "PUT" and (body is original or "service-maps" in path)):
                raise RuntimeError("cleanup unavailable")

        harness.request.side_effect = request
        harness.action.side_effect = RuntimeError("stop unavailable")
        guest = SimpleNamespace(harness=harness, vm="source", network={"name": "network"})
        with self.assertRaises(AssertionError) as raised:
            hardware_snapshot.verify(guest, "snapshot", {})
        self.assertIs(raised.exception, primary)
        harness.action.assert_called_once_with("target", "stop")
        self.assertEqual(attempted[-4:], [
            ("PUT", "/v1/service-maps/service"), ("DELETE", "/v1/service-maps/service?revision=2"),
            ("DELETE", "/v1/vms/target"), ("PUT", "/v1/vms/source"),
        ])
        self.assertEqual(len(primary.__notes__), 5)

    def test_cross_vm_failure_survives_target_and_source_cleanup_failures(self):
        primary = AssertionError("restore failed")
        attempted = []
        original = {"name": "source", "network": {"address6": "fd12::2"}}
        harness = MagicMock()
        def request(method, path, body=None):
            attempted.append((method, path))
            if method == "GET":
                return {"spec": original} if path == "/v1/vms/source" else {"address6": "fd12::3"}
            if (method, path) == ("POST", "/v1/vms"):
                return {"id": "target"}
            if path.endswith("/snapshots/restore"):
                raise primary
            if method == "DELETE" or (method == "PUT" and body is original):
                raise RuntimeError("cleanup unavailable")
        harness.request.side_effect = request
        guest = SimpleNamespace(harness=harness, vm="source", network={"name": "network"},
                                add=lambda *_: {"id": "service"}, remove=MagicMock())
        with self.assertRaises(AssertionError) as raised:
            ipv6_snapshot.cross_vm_legacy(guest, "snapshot", {})
        self.assertIs(raised.exception, primary)
        harness.action.assert_called_once_with("target", "stop")
        self.assertEqual(attempted[-2:], [("DELETE", "/v1/vms/target"), ("PUT", "/v1/vms/source")])
        self.assertTrue(any("delete snapshot target" in note for note in primary.__notes__))
        self.assertTrue(any("restore source definition" in note for note in primary.__notes__))

    def test_snapshot_failure_survives_both_outer_cleanup_failures(self):
        primary = AssertionError("snapshot admission failed")
        harness = MagicMock()
        def request(method, *_):
            if method == "DELETE":
                raise RuntimeError("snapshot cleanup unavailable")
            return {"id": "saved"}
        harness.request.side_effect = request
        guest = SimpleNamespace(harness=harness, vm="source",
                                policy=MagicMock(side_effect=[None, RuntimeError("policy cleanup unavailable")]))
        with patch.object(ipv6_recovery, "identity", return_value={}), \
                patch.object(ipv6_recovery, "_incompatible_restore"), \
                patch.object(ipv6_recovery, "_failed_restore", side_effect=primary):
            with self.assertRaises(AssertionError) as raised:
                ipv6_recovery._snapshot(guest)
        self.assertIs(raised.exception, primary)
        self.assertEqual(len(primary.__notes__), 2)
        self.assertEqual(guest.policy.call_args.args, ({"mode": "isolated"},))

    def test_cleanup_only_failure_is_reported_after_all_steps(self):
        first = RuntimeError("first cleanup failed")
        steps = [MagicMock(side_effect=first), MagicMock(), MagicMock(side_effect=ValueError("last cleanup failed"))]
        with self.assertRaises(RuntimeError) as raised:
            ipv6_snapshot.cleanup(*[(str(index), step) for index, step in enumerate(steps)])
        self.assertIs(raised.exception, first)
        for step in steps:
            step.assert_called_once_with()
        self.assertTrue(any("last cleanup failed" in note for note in first.__notes__))


class HardwareCleanup(unittest.TestCase):
    def test_unresponsive_guest_and_failed_steps_do_not_skip_host_cleanup(self):
        harness = SimpleNamespace(token="admin")
        calls = []

        def request(method, path, body=None):
            calls.append((method, path, harness.token))
            if path.endswith("/hardware") and method == "GET":
                return {"revision": 4}
            if path.endswith("/hardware") or method == "GET":
                raise OSError("fixture failure")

        harness.request = request
        harness.action = lambda vm, action: calls.append((action, vm, harness.token))
        guest = Guest.__new__(Guest)
        guest.harness, guest.token, guest.name = harness, "owner", "test"
        guest.vm, guest.network = "vm", {"name": "net"}
        guest.service = {"id": "service", "revision": 3}
        guest.call = MagicMock(side_effect=AssertionError("guest must not be consulted"))
        errors = guest.close()
        self.assertEqual(len(errors), 2, errors)
        self.assertEqual(calls, [
            ("GET", "/v1/vms/vm/hardware", "admin"),
            ("PUT", "/v1/vms/vm/hardware", "admin"),
            ("GET", "/v1/service-maps/service", "owner"),
            ("DELETE", "/v1/service-maps/service?revision=3", "owner"),
            ("stop", "vm", "admin"), ("DELETE", "/v1/vms/vm", "admin"),
            ("DELETE", "/v1/networks/net", "admin"),
        ])
        guest.call.assert_not_called()
        self.assertEqual(harness.token, "admin")

    def test_partial_constructor_failure_survives_member_cleanup_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            harness = SimpleNamespace(token="admin", results=Path(temporary))
            resources = SimpleNamespace(harness=harness, guests=[], enroll=lambda *_: {})
            managed = MagicMock()
            managed.__enter__.return_value = resources
            managed.__exit__.return_value = False
            calls = []

            def request(method, path, body=None):
                calls.append((method, path))
                if method == "POST" and path == "/v1/users":
                    return {"id": "member"}
                if path == "/v1/auth/login":
                    return {"token": "owner"}
                if path == "/v1/networks":
                    raise RuntimeError("primary network failure")
                if method == "DELETE":
                    raise OSError("secondary user deletion failure")

            harness.request = request
            # The guest-free socket identity case runs its own server and is not under test here.
            with patch.object(hardware, "Fixture", return_value=managed), patch.object(hardware, "socket_identity"):
                with self.assertRaisesRegex(RuntimeError, "primary network failure") as raised:
                    hardware.verify(harness)
            self.assertEqual(len(resources.guests), 1)
            self.assertEqual(harness.token, "admin")
            self.assertIn(("DELETE", "/v1/users/member"), calls)
            report = json.loads((harness.results / "hardware-acceptance.json").read_text())
            self.assertIn("secondary user deletion failure", report["cleanup_errors"][0])
            self.assertIn("secondary user deletion failure", raised.exception.__notes__[0])


class HardwareUsbDenials(unittest.TestCase):
    @unittest.skipUnless(shutil.which("openssl"), "fixture pairing tool is unavailable")
    def test_host_rejections_still_fail_the_denied_request_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = UsbFixture(Path(temporary))
            try:
                for operation in ("SavePairRecord", "DeletePairRecord"):
                    for udid in UDIDS:
                        with self.subTest(operation=operation, udid=udid):
                            before = fixture.snapshot()
                            with socket.socket(socket.AF_UNIX) as connection:
                                connection.settimeout(3)
                                connection.connect(str(fixture.path))
                                reply = mux_request(connection, {"MessageType": operation, "PairRecordID": udid})
                            self.assertNotEqual(reply["Number"], 0)
                            with self.assertRaisesRegex(AssertionError, operation + ":" + udid):
                                ensure_denials_stayed_local(before, fixture.snapshot())
                before = fixture.snapshot()
                with socket.socket(socket.AF_UNIX) as connection:
                    connection.settimeout(3)
                    connection.connect(str(fixture.path))
                    self.assertEqual(len(mux_request(connection, {"MessageType": "ListDevices"})["DeviceList"]), 2)
                ensure_denials_stayed_local(before, fixture.snapshot())
                self.assertEqual(fixture.failures, [])
            finally:
                fixture.close()


class SharedGuestFixture(unittest.TestCase):
    @unittest.skipUnless(all(shutil.which(tool) for tool in (
        "mkfs.ext4", "debugfs", "e2fsck", "resize2fs", "curl", "openssl", "ldd")),
        "fixture filesystem tools are unavailable")
    def test_private_disk_repairs_builder_owned_state_ancestors(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, _ = make_fixture(root)
            destination = root / "prepared.ext4"
            for target in ("/", "/run"):
                for field, value in (("uid", "1234"), ("gid", "1234"), ("mode", "040777")):
                    subprocess.run(["debugfs", "-w", "-R", f"set_inode_field {target} {field} {value}",
                                    str(source)], check=True, capture_output=True, timeout=10)
            helper = root / "firemage-guest"
            helper.write_bytes(b"fixture guest helper\n")
            fixture.prepare(source, destination, helper)
            installed = fixture.inode_metadata(destination, ["/usr/local/bin/firemage-guest"])["/usr/local/bin/firemage-guest"]
            self.assertEqual((installed["type"], installed["mode"], installed["uid"], installed["gid"], installed["size"]),
                             ("regular", 0o755, 0, 0, helper.stat().st_size))
            exported = root / "installed-helper"
            subprocess.run(["debugfs", "-R", f"dump /usr/local/bin/firemage-guest {exported}", str(destination)],
                           check=True, capture_output=True, timeout=10)
            self.assertEqual(exported.read_bytes(), helper.read_bytes())
            for target in ("/", "/run"):
                result = subprocess.run(["debugfs", "-R", f"stat {target}", str(destination)],
                                        check=True, capture_output=True, text=True, timeout=10)
                self.assertIn("Type: directory", result.stdout)
                self.assertRegex(result.stdout, r"Mode:\s+0755\b")
                self.assertRegex(result.stdout, r"User:\s+0\s+Group:\s+0\b")
            original = subprocess.run(["debugfs", "-R", "stat /run", str(source)],
                                      check=True, capture_output=True, text=True, timeout=10)
            self.assertRegex(original.stdout, r"User:\s+1234\s+Group:\s+1234\b")

    def test_empty_control_boot_and_legacy_mounts_use_managed_workload(self):
        for legacy in (False, True):
            with self.subTest(legacy=legacy), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                result = execute_init(root, ready=True, freezer=True, legacy=legacy)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((root / "events").read_text(), "managed\nuserdata\nworkload\n")
                self.assertFalse((root / "waits").exists())

    def test_optional_control_fallback_and_required_failure_are_bounded(self):
        for ready, required in ((True, True), (False, False), (False, True)):
            with self.subTest(ready=ready, required=required), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                result = execute_init(root, ready=ready, required=required)
                failed = required and not ready
                self.assertEqual(result.returncode, int(failed), result.stderr)
                self.assertEqual((root / "events").read_text(),
                                 "reboot\n" if failed else "userdata\nworkload\nreboot\n")
                if not ready:
                    self.assertEqual(len((root / "waits").read_text().splitlines()), 90)
                    self.assertIn("requested guest service failed" if required else
                                  "optional live guest updates unavailable", result.stderr)


class HelperFailureFixture(unittest.TestCase):
    def test_only_one_terminal_service_is_signaled(self):
        control = [HELPER, "--control", "/firemage/input/firemage/control.json"]
        for helpers, kill_status in (([[HELPER]], 0), ([control], 0), ([], 0),
                                     ([[HELPER], control], 0), ([control], 1)):
            with self.subTest(helpers=helpers, kill_status=kill_status), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                proc = root / "proc"
                unrelated = [
                    [HELPER, "--workload", "/bin/sh"],
                    [HELPER, "--main", "--", "/bin/sh", "-i"],
                    [HELPER, "--files", "/firemage/input/firemage/mounts.json"],
                    ["/bin/sh", "-c", " ".join(control)],
                    ["/other/helper", *control[1:]],
                    [*control, "unexpected"],
                ]
                for pid, argv in enumerate(helpers + unrelated, start=100):
                    process = proc / str(pid)
                    process.mkdir(parents=True)
                    (process / "cmdline").write_bytes(b"\0".join(arg.encode() for arg in argv) + b"\0")
                script = ('kill() { printf "%s\\n" "$*" >> "$SIGNALED"; return "$KILL_STATUS"; }; ' +
                          kill_terminal_helper_command().replace("/proc/", str(proc) + "/") +
                          "; echo WORKLOAD_CONTINUES")
                result = subprocess.run(["/bin/sh", "-c", script], capture_output=True, text=True,
                                        timeout=5, env={**os.environ, "SIGNALED": str(root / "signaled"),
                                                        "KILL_STATUS": str(kill_status)})
                succeeds = len(helpers) == 1 and kill_status == 0
                self.assertEqual(result.returncode, 0 if succeeds else 77, result.stderr)
                self.assertEqual(result.stdout, "WORKLOAD_CONTINUES\n" if succeeds else "")
                if len(helpers) == 1:
                    self.assertEqual((root / "signaled").read_text(), "100\n")
                else:
                    self.assertFalse((root / "signaled").exists())


class CgroupNamespace(unittest.TestCase):
    def test_private_dns_preserves_other_nss_databases(self):
        for original in ("passwd: files systemd\nhosts: files resolve [!UNAVAIL=return] dns\ngroup: files\n",
                         "passwd: files\n  hosts : resolve\nhosts: dns\n# keep this comment\n",
                         "passwd: files\ngroup: files"):
            with self.subTest(original=original), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                ipv6.write_resolver(directory, original)
                result = (directory / "nsswitch.conf").read_text().splitlines()
                self.assertEqual([line for line in result if line.partition(":")[0].strip() == "hosts"],
                                 ["hosts: files dns"])
                self.assertEqual([line for line in result if not line.startswith("hosts:")],
                                 [line for line in original.splitlines() if line.partition(":")[0].strip() != "hosts"])
                self.assertEqual((directory / "resolv.conf").read_text(),
                                 "nameserver 127.0.0.1\noptions timeout:1 attempts:1\n")

    def test_restoration_preserves_mount_identity_and_closes_descriptor_on_every_exit(self):
        host = {"mnt": "host-mount", "net": "host-network", "cgroup": "host-cgroup"}
        for outcome in ("success", "wrong-hierarchy", "missing-controller", "mount-failure",
                        "propagation-failure", "run-mount-failure", "shared-run",
                        "host-mount", "host-network", "changed-cgroup-namespace"):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                original, destination = root / "original", root / "destination"
                original.mkdir()
                destination.mkdir()
                host_run, private_run = root / "host-run", root / "private-run"
                host_run.mkdir()
                private_run.mkdir()
                visible_run = host_run
                (original / "cgroup.controllers").write_text(
                    "cpu pids" if outcome == "missing-controller" else "cpu memory pids")
                (destination / "cgroup.controllers").write_text("cpu memory pids")
                descriptor = os.open(original, os.O_PATH | os.O_DIRECTORY | os.O_CLOEXEC)
                original_identity = original.stat()
                namespace_ids = {"mnt": "child-mount", "net": "child-network", "cgroup": "host-cgroup"}
                if outcome.startswith("host-"):
                    namespace_ids["mnt" if outcome == "host-mount" else "net"] = outcome
                if outcome == "changed-cgroup-namespace":
                    namespace_ids["cgroup"] = "child-cgroup"

                propagation_mount = ("mount", "--make-rprivate", "/")
                run_mount = ("mount", "-t", "tmpfs", "-o", "mode=0755,nosuid,nodev", "tmpfs", "/run")
                cgroup_mount = ("mount", "-t", "cgroup2", "-o", "nosuid,nodev,noexec", "cgroup2", destination)

                def path(value):
                    self.assertEqual(value, "/run")
                    return visible_run

                def mount(*arguments, **kwargs):
                    nonlocal visible_run
                    self.assertEqual(kwargs, {})
                    preserved = os.fstat(descriptor)
                    self.assertEqual((preserved.st_dev, preserved.st_ino),
                                     (original_identity.st_dev, original_identity.st_ino))
                    if arguments == propagation_mount:
                        if outcome == "propagation-failure":
                            raise OSError("private propagation denied")
                        return
                    if arguments == run_mount:
                        if outcome == "run-mount-failure":
                            raise OSError("private run mount denied")
                        if outcome != "shared-run":
                            visible_run = private_run
                        return
                    self.assertEqual(arguments, cgroup_mount)
                    if outcome == "mount-failure":
                        raise OSError("mount denied")
                    if outcome != "wrong-hierarchy":
                        (destination / "cgroup.controllers").unlink()
                        destination.rmdir()
                        destination.symlink_to(original, target_is_directory=True)

                with patch.object(ipv6, "CGROUP_ROOT", destination), \
                        patch.object(ipv6, "Path", side_effect=path), \
                        patch.object(ipv6, "namespace_ids", return_value=namespace_ids), \
                        patch.object(ipv6, "command", side_effect=mount) as commands:
                    if outcome == "success":
                        evidence = ipv6.restore_cgroup(descriptor, host)
                        self.assertEqual(evidence["device"], original_identity.st_dev)
                        self.assertEqual(evidence["inode"], original.stat().st_ino)
                        self.assertEqual(evidence["controllers"], ["cpu", "memory", "pids"])
                        self.assertEqual(evidence["private_run"],
                                         {"device": private_run.stat().st_dev, "inode": private_run.stat().st_ino})
                        self.assertNotEqual(evidence["private_run"],
                                            {"device": host_run.stat().st_dev, "inode": host_run.stat().st_ino})
                    else:
                        with self.assertRaises(OSError if outcome in (
                                "mount-failure", "propagation-failure", "run-mount-failure") else AssertionError):
                            ipv6.restore_cgroup(descriptor, host)
                    if outcome.startswith("host-") or outcome == "changed-cgroup-namespace":
                        commands.assert_not_called()
                    else:
                        expected_calls = [propagation_mount]
                        if outcome != "propagation-failure":
                            expected_calls.append(run_mount)
                        if outcome not in ("propagation-failure", "run-mount-failure", "shared-run"):
                            expected_calls.append(cgroup_mount)
                        self.assertEqual([call.args for call in commands.call_args_list], expected_calls)
                with self.assertRaises(OSError) as closed:
                    os.fstat(descriptor)
                self.assertEqual(closed.exception.errno, errno.EBADF)

    def test_outer_fixture_closes_descriptor_and_removes_namespace_after_child_failure(self):
        for direct in (False, True):
            with self.subTest(direct=direct), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                harness = SimpleNamespace(binary=root / "firemage", fixtures=root, results=root)
                inherited = []
                resolver = root / "host-etc"
                resolver.mkdir()
                (resolver / "resolv.conf").write_text("nameserver 192.0.2.53\n")
                (resolver / "nsswitch.conf").write_text("passwd: files\nhosts: files resolve\n")

                def host_path(*parts):
                    path = Path(*parts)
                    return resolver / path.name if path.parent == Path("/etc") else path

                def child(arguments, **kwargs):
                    descriptor, = kwargs["pass_fds"]
                    inherited.append(descriptor)
                    self.assertEqual(os.fstat(descriptor).st_ino, ipv6.CGROUP_ROOT.stat().st_ino)
                    self.assertEqual(arguments[arguments.index("--cgroup-fd") + 1], str(descriptor))
                    self.assertIn("--direct" if direct else "--server", arguments)
                    configuration = next((root / "resolvers").iterdir())
                    self.assertEqual(sorted(path.name for path in configuration.iterdir()),
                                     sorted(ipv6.RESOLVER_FILES))
                    self.assertIn("hosts: files dns", (configuration / "nsswitch.conf").read_text())
                    return SimpleNamespace(returncode=31)

                with patch.object(ipv6, "RESOLVERS", root / "resolvers"), \
                        patch.object(ipv6, "Path", side_effect=host_path), \
                        patch.object(ipv6, "command", return_value=SimpleNamespace(stdout="")) as commands, \
                        patch.object(ipv6.subprocess, "run", side_effect=child):
                    with self.assertRaisesRegex(AssertionError, "acceptance failed: 31"):
                        ipv6.verify(harness, direct=direct)
                self.assertEqual(list((root / "resolvers").iterdir()), [])
                namespace = f"fm-ipv6-{os.getpid():x}-{'d' if direct else 's'}"
                commands.assert_any_call("ip", "netns", "delete", namespace)
                with self.assertRaises(OSError):
                    os.fstat(inherited[0])


class HardwareBluetoothResults(unittest.TestCase):
    def test_guest_exceptions_never_count_as_denials(self):
        failure = {"ok": False, "error": "TimeoutExpired", "timeout": 35, "stderr": "partial evidence"}
        guest = SimpleNamespace(call=lambda _: failure)
        with self.assertRaisesRegex(AssertionError, "partial evidence"):
            hardware_bluetooth_security.client(guest, "read", "--address", "AA:BB:CC:DD:EE:01")
        for code in (0, -9, 2, 101, 124):
            with self.subTest(code=code), self.assertRaises(AssertionError):
                hardware_bluetooth_security.denied({"code": code, "error": "unexpected"})
        hardware_bluetooth_security.denied({"code": 1, "error": "device unavailable"})
        timeout = {"code": 124, "error": "Bluetooth client deadline exceeded after 20 seconds\n"}
        with self.assertRaises(AssertionError):
            hardware_bluetooth_security.denied(timeout)
        hardware_bluetooth_security.denied(timeout, transport_unavailable=True)
        with self.assertRaises(AssertionError):
            hardware_bluetooth_security.denied({"code": 124, "error": "unrelated"}, transport_unavailable=True)

    def test_guest_timeout_retains_bounded_client_output_without_exit_code(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), hardware_guest.Handler)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            error = subprocess.TimeoutExpired("test-client", 35, output=b"x" * 10000, stderr=b"y" * 3000)
            with patch.object(hardware_guest, "probe", side_effect=error):
                request = urllib.request.Request(f"http://127.0.0.1:{server.server_port}", data=b'{"kind":"ble"}', method="POST")
                with urllib.request.urlopen(request, timeout=5) as response:
                    result = json.load(response)
            self.assertEqual(result["error"], "TimeoutExpired")
            self.assertEqual(result["timeout"], 35)
            self.assertEqual(len(result["output"]), 8192)
            self.assertEqual(len(result["stderr"]), 2048)
            self.assertNotIn("code", result)
        finally:
            server.shutdown()
            thread.join()
            server.server_close()


class HardwareReadiness(unittest.TestCase):
    def test_first_inventory_failure_preserves_the_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = hardware_fixture.Fixture.__new__(hardware_fixture.Fixture)
            fixture.harness = SimpleNamespace(results=Path(temporary))
            with patch.object(fixture, "inventory", side_effect=AssertionError("inventory HTTP 503")):
                with self.assertRaisesRegex(AssertionError, "inventory HTTP 503"):
                    fixture._ready()
            self.assertFalse((Path(temporary) / "hardware-backend-status.json").exists())

    def test_usb_observations_do_not_hide_bluetooth_startup(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = hardware_fixture.Fixture.__new__(hardware_fixture.Fixture)
            fixture.harness = SimpleNamespace(results=Path(temporary))
            capabilities = [
                {"method": "usbmuxd", "state": "present", "reason": None},
                {"method": "bluetooth", "state": "unavailable", "reason": "Bus authentication failed"},
            ]
            fixture.inventory = lambda: {"capabilities": capabilities, "observations": [{"id": "phone"}]}

            def wait(description, predicate, timeout):
                self.assertFalse(predicate())
                capabilities[1] = {"method": "bluetooth", "state": "present", "reason": None}
                self.assertTrue(predicate())

            with patch.object(hardware_fixture, "wait_for", side_effect=wait):
                fixture._ready()
            report = (Path(temporary) / "hardware-backend-status.json").read_text()
            self.assertNotIn("Bus authentication failed", report)

    def test_failed_backend_readiness_retains_operator_reason(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = hardware_fixture.Fixture.__new__(hardware_fixture.Fixture)
            fixture.harness = SimpleNamespace(results=Path(temporary))
            fixture.inventory = lambda: {"capabilities": [
                {"method": "usbmuxd", "state": "present", "reason": None},
                {"method": "bluetooth", "state": "unavailable", "reason": "Bus authentication failed"},
            ]}

            def wait(description, predicate, timeout):
                self.assertFalse(predicate())
                raise AssertionError("timed out")

            with patch.object(hardware_fixture, "wait_for", side_effect=wait):
                with self.assertRaisesRegex(AssertionError, "Bus authentication failed"):
                    fixture._ready()
            report = (Path(temporary) / "hardware-backend-status.json").read_text()
            self.assertIn("Bus authentication failed", report)


class UsbGadgetEcho(unittest.TestCase):
    def test_fresh_echo_reader_is_ready_after_each_ownership_transition(self):
        master, slave = pty.openpty()
        gadget = usbip_gadget.Gadget()
        gadget.serial_path = Path(os.ttyname(slave))
        os.close(slave)
        try:
            for _ in range(3):
                gadget.start_echo()
                self.assertTrue(gadget.echo_ready.is_set())
                payload = b"fresh-device-reader\x00\xff"
                os.write(master, payload)
                self.assertTrue(select.select([master], [], [], 2)[0])
                self.assertEqual(os.read(master, 65536), payload)
                gadget.stop_echo()
                self.assertFalse(gadget.echo_ready.is_set())
                self.assertIsNone(gadget.descriptor)
                self.assertIsNone(gadget.echo)
            self.assertEqual(gadget.echo_opens, 3)
        finally:
            gadget.stop_echo()
            os.close(master)

    def test_restore_stops_peripheral_reader_even_if_device_has_disappeared(self):
        gadget = usbip_gadget.Gadget()
        gadget.device = Path("/test/device")
        gadget.stop_echo = MagicMock()

        def disappeared():
            gadget.stop_echo.assert_called_once_with()
            return None

        gadget._find = disappeared
        self.assertFalse(gadget.verify_restored())

    def test_reopens_hung_up_serial_and_preserves_partial_nonblocking_writes(self):
        for phase, disconnect in (("read", b""), ("read", OSError(errno.EIO, "hung up")),
                                  ("setup", usbip_gadget.termios.error(errno.EIO, "hung up"))):
            with self.subTest(phase=phase, disconnect=disconnect):
                gadget = usbip_gadget.Gadget()
                gadget.serial_path = Path("/dev/ttyGS-test")
                writes = []

                def write(descriptor, value):
                    self.assertEqual(descriptor, 42)
                    writes.append(value)
                    if len(writes) == 1:
                        raise BlockingIOError(errno.EAGAIN, "try again")
                    if len(writes) == 2:
                        return 1
                    gadget.stop.set()
                    return len(value)

                with patch.object(usbip_gadget.os, "open", side_effect=[41, 42]) as opened, \
                        patch.object(usbip_gadget.os, "close") as closed, \
                        patch.object(usbip_gadget.tty, "setraw", side_effect=[disconnect, None] if phase == "setup" else None) as raw, \
                        patch.object(usbip_gadget.select, "select", side_effect=lambda read, write, *_: (read, write, [])), \
                        patch.object(usbip_gadget.os, "read", side_effect=[disconnect, b"a\x00\xff"] if phase == "read" else [b"a\x00\xff"]), \
                        patch.object(usbip_gadget.os, "write", side_effect=write), \
                        patch.object(gadget.stop, "wait", return_value=False):
                    gadget._echo()

                self.assertIsNone(gadget.error)
                self.assertIsNone(gadget.descriptor)
                self.assertEqual(opened.call_count, 2)
                self.assertTrue(all(call.kwargs == {"when": usbip_gadget.termios.TCSANOW}
                                    for call in raw.call_args_list))
                self.assertEqual([call.args[0] for call in closed.call_args_list], [41, 42])
                self.assertEqual(writes, [b"a\x00\xff", b"a\x00\xff", b"\x00\xff"])
                self.assertEqual((gadget.echo_read, gadget.echo_written, gadget.echo_opens), (3, 3, 2))


if __name__ == "__main__":
    unittest.main()
