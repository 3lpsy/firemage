"""Drive mount fixtures with control available before current userdata finishes."""
import contextlib
import copy
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import harness as helpers, mount_background, mount_permissions
from vm.accounts import OWNERS, account_userdata


def wait(description, predicate, timeout=90):
    for _ in range(12):
        value = predicate()
        if value:
            return value
    raise AssertionError(f"current fixture never became ready: {description}")


class Host:
    def __init__(self, directory, background=False):
        self.directory = self.results = directory
        self.mount_root = directory / "sources"
        self.mount_root.mkdir()
        self.uid_base = os.getuid()
        self.background = background
        self.boot = self.validated_boot = self.polls = 0
        self.serial = ""
        self.events, self.named = [], []
        self.mounts = []
        self.observed_state = "defined"
        self.initial, self.health = "pending", "disconnected"
        self.phase, self.token = "active", "first"

    def define(self, _name, _script, **spec):
        self.spec = spec
        return "fixture-vm"

    def action(self, _vm, action):
        self.events.append((self.boot, action))
        if action == "start":
            self.boot += 1
            self.polls = 0
            self.observed_state = "running"
            self.phase, self.token = "active", f"boot-{self.boot}"
            self.initial, self.health = "pending", "disconnected"
        elif action == "pause":
            self.phase, self.observed_state, self.initial = "suspended", "paused", "complete"
        elif action == "resume":
            self.phase, self.observed_state, self.initial = "active", "running", "complete"
        elif action == "stop":
            self.observed_state = "stopped"
        return {"state": self.observed_state}

    def console(self, _vm):
        if self.observed_state == "running" and self.validated_boot != self.boot:
            self.polls += 1
            if self.polls == 3:
                self.validated_boot = self.boot
                self.events.append((self.boot, "userdata-validated"))
                self.serial += ("BACKGROUND_USERDATA_READY\nBACKGROUND_MAIN_READY\n" if self.background
                                else mount_permissions.READY + "\n")
                self.events.append((self.boot, "current-ready"))
        return self.serial

    def request(self, method, path, body=None):
        if method == "POST" and path == "/v1/mounts":
            identifier = f"mount-{len(self.mounts)}"
            self.mounts.append(identifier)
            return {"id": identifier}
        if method == "GET" and path.startswith("/v1/mounts/"):
            return {"attachments": []}
        if path.endswith("/mounts/status"):
            return {"availability": "current", "phase": self.phase, "run_token": self.token,
                    "mounts": [{"mount_id": value, "initial": "complete" if index == 0 and self.token != "restored" else self.initial,
                                "health": "healthy" if index == 0 else self.health}
                               for index, value in enumerate(self.mounts)]}
        if method == "POST" and path.endswith("/snapshots"):
            return {"id": "snapshot"}
        if path.endswith("/snapshots/restore"):
            self.observed_state, self.phase, self.token, self.initial = "paused", "suspended", "restored", "pending"
            return {"state": "paused"}
        if method == "GET" and path == "/v1/vms/fixture-vm":
            spec = copy.deepcopy(self.spec)
            if spec.get("mounts") == []:
                spec.pop("mounts")
            return {"spec": spec, "spec_revision": "fixture-revision",
                    "state": self.observed_state}
        if method == "PUT" and path == "/v1/vms/fixture-vm":
            self.spec = body
        if method == "PUT" and path == "/v1/vms/fixture-vm/mounts":
            if body["mounts"] and body["mounts"][0]["guest_path"] == "/cache":
                raise AssertionError('PUT /v1/vms/fixture-vm/mounts: HTTP 400: '
                                     '{"error":"volume cache cannot be at or under a synchronized mount"}')
            self.spec["mounts"] = copy.deepcopy(body["mounts"])
        return {}

    def state(self, _vm, expected):
        assert self.observed_state == expected, self.observed_state


class Shell:
    def __init__(self, host, arguments):
        self.host, self.arguments, self.output = host, arguments, b"BACKGROUND_SHELL_ALIVE"
        self.exited = False
        self.process = SimpleNamespace(poll=lambda: 0 if self.exited else None,
                                      send_signal=lambda _signal: setattr(self, "exited", True))

    def wait(self, timeout=90):
        if "--user" in self.arguments:
            user = self.arguments[self.arguments.index("--user") + 1]
            if user != "root":
                self.host.named.append((self.host.boot, user))
                if self.host.validated_boot != self.host.boot:
                    return 255, "Error: unknown guest user\r\n"
        script = self.arguments[-1]
        if "sibling-write" in script:
            (self.host.mount_root / "background-healthy/reply").write_text("sibling-write\n")
        if "mount-aliases.py" in script:
            return 0, "FIREMAGE_MOUNT_ALIASES_REJECTED"
        if "mounts wait" in script and script.endswith("--timeout 1"):
            return 4, ""
        if "mounts status" in script:
            return 0, '{"initial":"pending"}'
        return 0, "BACKGROUND_DISCONNECT_SHELL_ALIVE"

    def until(self, *_args):
        pass

    def read(self, *_args):
        self.output += b"BACKGROUND_SHELL_ALIVE"


class Source:
    def __init__(self, host, _mount, _path, name):
        self.host = host
        host.health = "healthy"
        if name != "delayed":
            host.initial = "complete"

    def close(self):
        self.host.health = "disconnected"


class SourceIdentity(unittest.TestCase):
    def test_reconnect_labels_preserve_mount_identity_and_distinct_logs(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            root = directory / "source"
            root.mkdir()
            host = SimpleNamespace(directory=directory, results=directory, binary="candidate",
                                   uid_base=os.getuid(), env={}, base="https://fixture.invalid",
                                   token="fixture")
            calls, clients = [], []

            def spawn(arguments, **options):
                calls.append((arguments, options["stdout"]))
                return SimpleNamespace(poll=lambda: 0)

            with patch.object(mount_background.subprocess, "Popen", side_effect=spawn):
                try:
                    mount = "11111111-1111-4111-8111-111111111111"
                    for label in ("delayed", "same-run-reconnect", "persistent-restart"):
                        clients.append(mount_background.Source(host, mount, root, label))
                    clients.append(mount_background.Source(
                        host, "22222222-2222-4222-8222-222222222222", root, "independent"))
                    states = [Path(arguments[arguments.index("--state") + 1])
                              for arguments, _ in calls]
                    self.assertEqual(states[0], states[1])
                    self.assertEqual(states[0], states[2])
                    self.assertNotEqual(states[0], states[3])
                    self.assertEqual(len({log.name for _, log in calls}), 4)
                    self.assertTrue(all(state.parent == directory for state in states))
                    self.assertTrue(all(state != root and root not in state.parents for state in states))
                    self.assertTrue(all("--rebind" not in arguments for arguments, _ in calls))
                finally:
                    for client in clients:
                        client.close()
            self.assertTrue(all(log.closed for _, log in calls))


class CurrentBoot(unittest.TestCase):
    def setUp(self):
        ownership = patch("os.chown")
        ownership.start()
        self.addCleanup(ownership.stop)

    def test_ownership_verify_waits_for_all_three_current_userdata_runs(self):
        with tempfile.TemporaryDirectory() as temporary:
            host = Host(Path(temporary))

            def rename(_host, _vm, _path, _source, user):
                self.assertEqual(host.validated_boot, host.boot, (host.boot, user))
                mount_permissions.shell(host, "fixture-vm", "fixture rename", user)

            with patch.object(mount_permissions, "prepare", return_value=Path(temporary) / "disk"), \
                    patch.object(mount_permissions, "Shell", Shell), \
                    patch.object(mount_permissions, "wait_for", wait), \
                    patch.object(mount_permissions, "rename_into_root", side_effect=rename), \
                    contextlib.redirect_stdout(io.StringIO()):
                mount_permissions.verify(host, None)
            self.assertEqual(host.boot, 3)
            for boot in range(1, 4):
                self.assertIn((boot, "userdata-validated"), host.events)
                self.assertIn((boot, "current-ready"), host.events)
            self.assertEqual({boot for boot, _ in host.named}, {1, 2, 3})
            self.assertIn((3, "mount-owner-two"), host.named)

    def test_marker_requires_a_new_complete_exact_line(self):
        serial = ["READY\n", "READY\nNOT_READY\n", "READY\nREADY", "READY\nREADY-suffix\n",
                  "READY\nREADY\r\r\n", "READY\nREADY\r\n"]
        host = SimpleNamespace(console=lambda _vm: serial.pop(0))
        ready = helpers.workload_ready(host, "fixture-vm", "READY")
        self.assertFalse(ready())
        self.assertFalse(ready())
        self.assertFalse(ready())
        self.assertFalse(ready())
        self.assertTrue(ready())

    def test_rotation_does_not_turn_a_previous_marker_into_current_readiness(self):
        serial = ["READY\nREADY\n", "", "READY\n", "READY\nREADY\n"]
        host = SimpleNamespace(console=lambda _vm: serial.pop(0))
        ready = helpers.workload_ready(host, "fixture-vm", "READY")
        self.assertFalse(ready())
        self.assertFalse(ready())
        self.assertFalse(ready())

    def test_background_verify_waits_for_restart_userdata_before_reader(self):
        with tempfile.TemporaryDirectory() as temporary:
            host = Host(Path(temporary), background=True)
            with patch.object(mount_background, "Shell", Shell), \
                    patch.object(mount_background, "Source", Source), \
                    patch.object(mount_background, "wait_for", wait), \
                    patch.object(mount_background, "job_flush"), \
                    patch.object(mount_background, "queued_stop"), \
                    patch.object(mount_background, "verify_lifecycle"), \
                    patch.object(mount_background, "verify_conflicts"), \
                    contextlib.redirect_stdout(io.StringIO()):
                mount_background.verify(host, {})
            self.assertEqual(host.boot, 2)
            self.assertIn((2, "userdata-validated"), host.events)
            self.assertIn((2, "reader"), host.named)

    def test_synthetic_account_validation_refuses_duplicates_and_malformed_rows(self):
        with tempfile.TemporaryDirectory() as temporary:
            host = Host(Path(temporary))
            with patch.object(mount_permissions, "prepare", return_value=Path(temporary) / "disk"), \
                    patch.object(mount_permissions, "Shell", Shell), \
                    patch.object(mount_permissions, "wait_for", wait), \
                    patch.object(mount_permissions, "rename_into_root"), \
                    contextlib.redirect_stdout(io.StringIO()):
                mount_permissions.verify(host, None)
            self.assertEqual(host.spec["userdata"], account_userdata(OWNERS))
            script = host.spec["userdata"]
            accounts = ("mount-owner:x:1000:1000::/tmp:/bin/sh\n",
                        "mount-owner-two:x:1001:1001::/tmp:/bin/sh\n")
            for content, okay in (("root:x:0:0::/:/bin/sh\n", True),
                                   ("".join(accounts), True),
                                   (accounts[0] * 2 + accounts[1], False),
                                   ("mount-owner:x:invalid:1000::/tmp:/bin/sh\n" + accounts[1], False)):
                with self.subTest(content=content):
                    passwd = Path(temporary) / "passwd"
                    passwd.write_text(content)
                    local_script = script.replace("sync /etc/passwd /etc", f"sync {passwd} {temporary}")
                    result = subprocess.run(["/bin/sh", "-c", local_script.replace("/etc/passwd", str(passwd))],
                                            capture_output=True, text=True, timeout=5)
                    self.assertEqual(result.returncode == 0, okay, result)
                    if not okay:
                        self.assertIn("FIXTURE_ACCOUNT_INVALID", result.stdout)


if __name__ == "__main__":
    unittest.main()
