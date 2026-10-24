#!/usr/bin/env python3
"""Prebuilt browser tests must not replace the application under test."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class PrebuiltTests(unittest.TestCase):
    def test_prebuilt_path_bypasses_application_and_ui_builds(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            (work / 'ci/build').mkdir(parents=True)
            (work / 'ci/build/cargo.sh').write_text('printf "%s\\n" "$*" > "$CALL_LOG"\n')
            binary = work / 'production host'
            binary.write_text('#!/bin/sh\nexit 0\n')
            binary.chmod(0o755)
            calls = work / 'calls'
            env = dict(os.environ, FIREMAGE_E2E_BINARY=str(binary), CALL_LOG=str(calls),
                       FIREMAGE_CI_RESULTS_DIR=str(work / 'results'))
            result = subprocess.run(['bash', str(ROOT / 'ci/runner/run-webui-e2e.sh')],
                                    cwd=work, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(calls.read_text().startswith('nextest run -p firemage-webui-e2e '))
            calls.unlink()
            binary.unlink()
            result = subprocess.run(['bash', str(ROOT / 'ci/runner/run-webui-e2e.sh')],
                                    cwd=work, env=env, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(calls.exists())


if __name__ == '__main__':
    unittest.main()
