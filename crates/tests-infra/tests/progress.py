"""Exercise live stage output and exception propagation without a guest or CI runner."""
import io
import os
from pathlib import Path
import re
import selectors
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
import progress
from vm.harness import wait_for

LINE = re.compile(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z (START|WAIT|END|FAIL) (.+) elapsed=(\d+\.\d{3})s(?: .*)?$")


class Progress(unittest.TestCase):
    def test_live_flush_nested_stages_and_failure_without_argument_values(self):
        code = '''import sys
from progress import case, stage
@case("inner case")
def inner(argument):
    return argument
with stage("outer case"):
    sys.stdin.readline()
    assert inner("secret-argument-sentinel") == "secret-argument-sentinel"
    error = RuntimeError("secret-error-sentinel")
    try:
        with stage("failing case"):
            raise error
    except RuntimeError as caught:
        assert caught is error
    sys.stdin.readline()
'''
        process = subprocess.Popen([sys.executable, "-B", "-c", code],
            env={"PYTHONPATH": str(SCRIPTS)}, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                self.assertTrue(selector.select(5), "START was not flushed before the stage blocked")
                first = process.stdout.readline()
            self.assertIsNone(process.poll(), "stage finished before its blocked START was observed")
            self.assertIn("START outer case", first)
            process.stdin.write("continue\n")
            process.stdin.flush()
            pending = b""
            deadline = time.monotonic() + 5
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                while b"FAIL failing case" not in pending:
                    ready = selector.select(max(0, deadline - time.monotonic()))
                    self.assertTrue(ready, "FAIL was not flushed while the child remained blocked")
                    chunk = os.read(process.stdout.fileno(), 4096)
                    self.assertTrue(chunk, "child exited without reporting FAIL")
                    pending += chunk
            self.assertIsNone(process.poll(), "FAIL was only observed after the child exited")
            tail, errors = process.communicate("finish\n", timeout=5)
            output = pending.decode() + tail
            self.assertEqual(process.returncode, 0, errors)
            lines = (first + output).splitlines()
            matches = [LINE.fullmatch(line) for line in lines]
            self.assertTrue(all(matches), lines)
            self.assertEqual([(m[1], m[2]) for m in matches], [
                ("START", "outer case"), ("START", "inner case"), ("END", "inner case"),
                ("START", "failing case"), ("FAIL", "failing case"), ("END", "outer case")])
            self.assertIn("error=RuntimeError", lines[4])
            self.assertNotIn("secret-", first + output + errors)
            self.assertTrue(all(float(m[3]) >= 0 for m in matches))
        finally:
            if process.poll() is None:
                process.kill()
            process.wait()
            for stream in (process.stdin, process.stdout, process.stderr):
                stream.close()

    def test_wait_heartbeat_preserves_poll_order_value_and_timeout_error(self):
        now = [0.0]
        calls = []
        sleeps = []
        def predicate():
            calls.append(len(calls))
            now[0] += 8
            return "complete" if len(calls) == 3 else False
        def sleep(seconds):
            sleeps.append(seconds)
        output = io.StringIO()
        with patch.object(progress.time, "monotonic", lambda: now[0]), \
                patch.object(progress.time, "sleep", sleep), patch("sys.stdout", output):
            self.assertEqual(wait_for("fixture completion", predicate, 90), "complete")
        self.assertEqual(calls, [0, 1, 2])
        self.assertEqual(sleeps, [0.2, 0.2])
        self.assertEqual([LINE.fullmatch(line)[1] for line in output.getvalue().splitlines()],
                         ["START", "WAIT", "END"])
        self.assertIn("timeout=90s", output.getvalue())
        with patch("sys.stdout", io.StringIO()):
            with self.assertRaisesRegex(AssertionError, "^Timed out waiting for expired fixture$"):
                wait_for("expired fixture", lambda: self.fail("expired wait called predicate"), 0)

    def test_original_base_exception_survives_closed_console(self):
        class ClosedConsole:
            def write(self, _value):
                raise BrokenPipeError("console is closed")
        failure = SystemExit(23)
        with patch("sys.stdout", ClosedConsole()):
            try:
                with progress.stage("interrupted fixture"):
                    raise failure
            except BaseException as caught:
                self.assertIs(caught, failure)
            else:
                self.fail("stage swallowed the interruption")

    def test_labels_are_bounded_and_control_characters_do_not_make_new_lines(self):
        output = io.StringIO()
        with patch("sys.stdout", output):
            with progress.stage("fixture\n\x1b" + "x" * 300):
                pass
        lines = output.getvalue().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertTrue(all(LINE.fullmatch(line) for line in lines))
        self.assertEqual(len(LINE.fullmatch(lines[0])[2]), 240)
        self.assertNotIn("\x1b", output.getvalue())


if __name__ == "__main__":
    unittest.main()
