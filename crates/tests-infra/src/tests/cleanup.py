"""Check fixture disposal delegation and evidence retention without host mutations."""
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, sys.argv.pop(1))
from vm.cleanup import dispose


class DisposalTests(unittest.TestCase):
    def fixture(self, root):
        directory = root / "fixture"
        data = directory / "data"
        data.mkdir(parents=True)
        (data / "ownership-evidence").write_text("retain until verified disposal")
        return SimpleNamespace(
            binary=Path("/candidate/firemage"), data=data, directory=directory,
            results=root / "results", env={"FIXTURE": "yes"},
            cgroup_parent="firemage-cleanup-native-test-absent",
            runtime_arguments=lambda: ["--network-route-table", "61822",
                                       "--network-rule-priority", "100"],
        )

    def test_success_delegates_to_production_and_removes_only_fixture(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            harness = self.fixture(root)
            sentinel = root / "unrelated"
            sentinel.write_text("preserve")
            with patch("vm.cleanup.subprocess.run") as run, \
                    patch("vm.cleanup.cleanup_cgroup") as cgroups:
                dispose(harness)
            command = run.call_args.args[0]
            self.assertEqual(command[:4], [harness.binary, "direct", "--data-dir", harness.data])
            self.assertIn("--network-route-table", command)
            self.assertEqual(command[-3:], ["dispose", "--yes", "--force"])
            self.assertEqual(run.call_args.kwargs["env"], harness.env)
            self.assertEqual(run.call_args.kwargs["timeout"], 450)
            self.assertEqual(cgroups.call_count, 2)
            self.assertFalse(harness.directory.exists())
            self.assertEqual(sentinel.read_text(), "preserve")
            self.assertTrue((harness.results / "vm-cleanup.log").exists())

    def test_failed_or_timed_out_disposal_keeps_identity_and_avoids_forced_cleanup(self):
        for failure in (subprocess.CalledProcessError(1, "dispose"),
                        subprocess.TimeoutExpired("dispose", 450)):
            with self.subTest(failure=type(failure).__name__), tempfile.TemporaryDirectory() as temporary:
                harness = self.fixture(Path(temporary))
                before = harness.data.stat()
                with patch("vm.cleanup.subprocess.run", side_effect=failure), \
                        patch("vm.cleanup.cleanup_cgroup") as cgroups:
                    with self.assertRaisesRegex(AssertionError, "retained"):
                        dispose(harness)
                after = harness.data.stat()
                self.assertEqual((before.st_dev, before.st_ino), (after.st_dev, after.st_ino))
                self.assertTrue((harness.data / "ownership-evidence").exists())
                cgroups.assert_not_called()


if __name__ == "__main__":
    unittest.main()
