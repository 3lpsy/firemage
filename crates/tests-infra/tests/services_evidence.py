"""Exercise bounded diagnostic processes and trusted current-run log selection."""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import service_maps_evidence as evidence

VM = "125a5b66-f63c-44a2-93de-471d9f07e9c1"
RUN = "4df45194-52c8-4e27-bba4-ab0c60b470e8"


class Evidence(unittest.TestCase):
    def test_flat_network_api_selects_exact_family_gateway_and_rejects_invalid_identity(self):
        network = "1f7caa32-fbb4-4c20-842c-b2205d3014d6"
        definition = json.loads('{"gateway":"198.19.251.1","gateway6":"fd00:251::1",'
            '"id":"1f7caa32-fbb4-4c20-842c-b2205d3014d6","name":"collector",'
            '"policy":{"mode":"isolated"},"subnet":"198.19.251.0/24","subnet6":"fd00:251::/64"}')
        attachment = {"network": network, "address": "198.19.251.4", "address6": "fd00:251::4"}
        with patch.object(evidence, "_api", return_value=definition) as api, \
                patch.object(evidence, "_command", return_value={"exit_code": 0}) as command:
            for key, family, address, gateway in (
                    ("address", "-4", "198.19.251.4", "198.19.251.1"),
                    ("address6", "-6", "fd00:251::4", "fd00:251::1")):
                self.assertEqual(evidence._bound_route(None, attachment, key), {"exit_code": 0})
                api.assert_called_with(None, "/v1/networks/" + network)
                command.assert_called_with(["ip", "-j", "-N", family, "route", "get", address, "from", gateway])
            command.reset_mock()
            with self.assertRaises(ValueError):
                evidence._bound_route(None, {**attachment, "network": "../" + network}, "address")
            with self.assertRaises(ValueError):
                evidence._bound_route(None, {**attachment, "address": "198.19.251.4;bad"}, "address")
            with patch.dict(definition, gateway="fd00:251::1"):
                with self.assertRaisesRegex(AssertionError, "gateway family differs"):
                    evidence._bound_route(None, attachment, "address")
            command.assert_not_called()

    def test_real_process_output_is_bounded_and_nonzero_status_retained(self):
        before = set(Path("/proc/self/fd").iterdir())
        result = evidence._command([sys.executable, "-c",
            "import sys;sys.stdout.write('x'*200000+'TAIL');sys.stderr.write('e'*8000+'ERR');sys.exit(7)"])
        self.assertEqual(result["exit_code"], 7)
        self.assertEqual(len(result["stdout"]), evidence.LIMIT)
        self.assertEqual(len(result["stderr"]), 4096)
        self.assertTrue(result["stdout"].endswith("TAIL"))
        self.assertTrue(result["stderr"].endswith("ERR"))
        self.assertEqual(result["truncated"], {"stdout": True, "stderr": True})
        self.assertEqual(set(Path("/proc/self/fd").iterdir()), before)

    def test_timeout_closes_owned_child_pipes_and_keeps_collection_error(self):
        before = set(Path("/proc/self/fd").iterdir())
        with self.assertRaises(subprocess.TimeoutExpired) as raised:
            evidence._command([sys.executable, "-c", "import time;time.sleep(20)"])
        self.assertEqual(raised.exception.timeout, 3)
        self.assertEqual(set(Path("/proc/self/fd").iterdir()), before)
        result = evidence._attempt(lambda: evidence._command(["/nonexistent-fixture-command"]))
        self.assertIn("error", result)

    def test_current_run_tail_is_bounded_and_unsafe_paths_are_not_read(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            host = SimpleNamespace(data=root / "data", results=root / "results")
            host.results.mkdir()
            directory = host.data / "vms" / VM / "runs" / RUN
            directory.mkdir(parents=True)
            serial = directory / "serial.log"
            serial.write_text("discarded-prefix\n" + "x" * evidence.LIMIT + "\ncurrent-run-private-sentinel\n")
            with patch.object(evidence, "_api", return_value={"runs": [{"id": RUN}]}):
                result = evidence._serial(host, VM)
                self.assertEqual(result["run"], RUN)
                self.assertEqual(len(result["tail"].encode()), evidence.LIMIT)
                self.assertNotIn("discarded-prefix", result["tail"])
                console = io.StringIO()
                with contextlib.redirect_stdout(console):
                    evidence._save(host, "services-failure.json", {"serial": result})
                self.assertEqual(json.loads((host.results / "services-failure.json").read_text()), {"serial": result})
                self.assertNotIn("private-sentinel", console.getvalue())
                self.assertNotIn("\"serial\"", console.getvalue())

                outside = root / "outside"
                outside.write_text("must-not-read-outside")
                serial.unlink()
                serial.symlink_to(outside)
                self.assertIn("error", evidence._attempt(lambda: evidence._serial(host, VM)))
                serial.unlink()
                serial.mkdir()
                self.assertIn("error", evidence._attempt(lambda: evidence._serial(host, VM)))
                serial.rmdir()
                original = directory.with_name("saved-run")
                directory.rename(original)
                directory.symlink_to(original, target_is_directory=True)
                self.assertIn("error", evidence._attempt(lambda: evidence._serial(host, VM)))
                self.assertRaises((ValueError, AssertionError), evidence._serial, host, "../" + VM)
            with patch.object(evidence, "_api", return_value={"runs": [{"id": "../" + RUN}]}):
                self.assertRaises((ValueError, AssertionError), evidence._serial, host, VM)


if __name__ == "__main__":
    unittest.main()
