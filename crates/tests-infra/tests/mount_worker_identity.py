"""Select the confined payload and fence crash injection with real pidfd/PTY lifetime."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm.cli_shell import Shell
from vm.direct_mounts import process_identity
from vm.mount_races import ensure_terminal_live, mount_writer


class MountWriter(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.proc = self.root / "proc"
        self.proc.mkdir()
        self.binary, self.state, self.source = [self.root / name for name in ("binary", "state", "source")]
        self.binary.write_bytes(b"pinned candidate")
        self.state.mkdir()
        self.source.mkdir()
        self.expected = tuple((metadata.st_dev, metadata.st_ino) for metadata in
                              (path.stat() for path in (self.binary, self.state, self.source)))
        self.identities = {41: "56105", 42: "56105"}
        self.record(41, argv=b"/usr/bin/bwrap\0--unshare-pid\0--\0/worker\0--internal-mount-worker\0")
        self.record(42)

    def record(self, pid, *, argv=b"/worker\0--internal-mount-worker\0", start="56105", leader=None):
        root = self.proc / str(pid)
        root.mkdir()
        (root / "root").mkdir()
        (root / "cmdline").write_bytes(argv)
        (root / "status").write_text(f"Tgid:\t{pid if leader is None else leader}\n")
        self.start(pid, start)
        for path, target in ((root / "exe", self.binary), (root / "root/state", self.state),
                             (root / "root/source", self.source)):
            path.symlink_to(target)

    def start(self, pid, value):
        (self.proc / str(pid) / "stat").write_text(f"{pid} (worker) " + " ".join(["S", *["0"] * 18, value]))

    def select(self, identities=None, *, pidfd=None):
        observations = {}
        result = mount_writer(self.identities if identities is None else identities,
                              self.expected, observations, proc=self.proc, pidfd=pidfd)
        return result, observations

    def test_wrapper_and_payload_share_roots_and_tick_but_only_payload_matches(self):
        old = [pid for pid in self.identities if b"--internal-mount-worker" in
               (self.proc / str(pid) / "cmdline").read_bytes() and
               (self.proc / str(pid) / "root/state").samefile(self.state)]
        self.assertEqual(old, [41, 42])
        writer, evidence = self.select()
        self.assertEqual(writer, (42, "56105"))
        self.assertEqual([row["matches"] for row in evidence["candidates"]], [False, True])
        self.assertNotIn("argv", evidence["candidates"][0])
        self.assertEqual(evidence["omitted"], 0)

    def test_extra_empty_arguments_partial_frames_and_foreign_payloads_are_refused(self):
        for argv in (b"/worker\0--internal-mount-worker\0\0", b"/worker\0--internal-mount-worker",
                     b"/worker\0--internal-mount-worker\0extra\0", b"/other\0--internal-mount-worker\0",
                     b"/worker\0prefix--internal-mount-worker\0"):
            with self.subTest(argv=argv):
                (self.proc / "42/cmdline").write_bytes(argv)
                with self.assertRaisesRegex(AssertionError, "ambiguous"):
                    self.select()

    def test_executable_and_both_roots_must_match_the_pinned_inodes(self):
        for relative in ("exe", "root/state", "root/source"):
            with self.subTest(path=relative):
                path = self.proc / "42" / relative
                target = path.readlink()
                path.unlink()
                path.symlink_to(self.root)
                with self.assertRaisesRegex(AssertionError, "ambiguous"):
                    self.select()
                path.unlink()
                path.symlink_to(target)

    def test_stale_start_thread_and_incomplete_metadata_are_refused(self):
        self.start(42, "56106")
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select()
        self.start(42, "56105")
        (self.proc / "42/status").write_text("Tgid:\t41\n")
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select()
        (self.proc / "42/status").write_text("Name:\tworker\n")
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select()
        (self.proc / "42/status").write_text("Tgid:\t42\n")
        (self.proc / "42/root/source").unlink()
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select()

    def test_zero_and_two_payloads_keep_strict_uniqueness(self):
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select({41: "56105"})
        self.record(43)
        with self.assertRaisesRegex(AssertionError, "ambiguous"):
            self.select({**self.identities, 43: "56105"})

    def test_real_live_pidfd_requires_identity_recheck_and_refuses_exited_process(self):
        child = subprocess.Popen([sys.executable, "-c", "import sys; sys.stdin.read()"],
                                 stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        descriptor = os.pidfd_open(child.pid)
        try:
            start = process_identity(child.pid)
            self.record(child.pid, start=start)
            self.assertEqual(self.select({child.pid: start}, pidfd=descriptor)[0], (child.pid, start))
            self.start(child.pid, str(int(start) + 1))
            with self.assertRaisesRegex(AssertionError, "ambiguous"):
                self.select({child.pid: start}, pidfd=descriptor)
            self.start(child.pid, start)
            child.stdin.close()
            self.assertEqual(child.wait(timeout=5), 0)
            with self.assertRaisesRegex(AssertionError, "exited before injection"):
                self.select({child.pid: start}, pidfd=descriptor)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)
            if not child.stdin.closed:
                child.stdin.close()
            os.close(descriptor)


class TerminalOverlap(unittest.TestCase):
    def drive(self, output, *, exited=False):
        shell = Shell.__new__(Shell)
        shell.master, shell.slave = os.openpty()
        shell.output = b""
        shell.process = subprocess.Popen([sys.executable, "-c", "import sys; sys.stdin.read()"],
                                         stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            os.write(shell.slave, output)
            if exited:
                shell.process.stdin.close()
                self.assertEqual(shell.process.wait(timeout=5), 0)
            ensure_terminal_live(shell)
            self.assertIn(output.rstrip(b"\n"), shell.output.replace(b"\r", b""))
        finally:
            if shell.process.poll() is None:
                shell.process.kill()
                shell.process.wait(timeout=5)
            if not shell.process.stdin.closed:
                shell.process.stdin.close()
            os.close(shell.slave)
            os.close(shell.master)

    def test_live_terminal_is_drained_before_injection(self):
        self.drive(b"RACE_SESSION_OPEN\n")

    def test_pending_survival_marker_or_exited_cli_refuses_injection(self):
        with self.assertRaisesRegex(AssertionError, "missed the live terminal"):
            self.drive(b"RACE_SESSION_SURVIVED\n")
        with self.assertRaisesRegex(AssertionError, "missed the live terminal"):
            self.drive(b"RACE_SESSION_OPEN\n", exited=True)


if __name__ == "__main__":
    unittest.main()
