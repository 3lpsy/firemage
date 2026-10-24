"""Exercise generated guest account setup, byte validation and durability ordering."""
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm.accounts import OWNERS, READER, account_diagnostics, account_userdata, records

ROOT = b"root:x:0:0::/:/bin/sh\n"


class Accounts(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.passwd = self.directory / "passwd"
        self.bin = self.directory / "bin"
        self.bin.mkdir()
        self.events = self.directory / "events"
        wrapper = self.bin / "sync"
        wrapper.write_text(f"#!{sys.executable}\n" + """import json, os, pathlib, sys
directory = pathlib.Path(os.environ['ACCOUNT_DIRECTORY'])
assert sys.argv[1:] == [str(directory / 'passwd'), str(directory)]
assert (directory / 'passwd').read_bytes() == (directory / 'expected').read_bytes()
with (directory / 'events').open('a') as log:
    log.write('validated-before-sync\\n')
if os.environ.get('ACCOUNT_SYNC_FAILURE'):
    sys.exit(1)
for path in sys.argv[1:]:
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
with (directory / 'events').open('a') as log:
    log.write('synced-file-and-parent\\n')
""")
        wrapper.chmod(0o755)

    def script(self, script):
        return script.replace("/etc/passwd", shlex.quote(str(self.passwd))).replace(
            "sync " + shlex.quote(str(self.passwd)) + " /etc",
            "sync " + shlex.quote(str(self.passwd)) + " " + shlex.quote(str(self.directory)))

    def run_setup(self, accounts=OWNERS, failure=False):
        expected = ROOT + b"".join((row + "\n").encode() for _, row in records(accounts))
        (self.directory / "expected").write_bytes(expected)
        environment = dict(os.environ, ACCOUNT_DIRECTORY=str(self.directory),
                           PATH=str(self.bin) + os.pathsep + os.environ["PATH"])
        if failure:
            environment["ACCOUNT_SYNC_FAILURE"] = "1"
        return subprocess.run(["/bin/sh", "-c", self.script(account_userdata(accounts)) + "printf 'READY\\n'\n"],
                              env=environment, capture_output=True, timeout=5)

    def test_plain_setup_and_restart_sync_canonical_rows_before_ready(self):
        for accounts in (OWNERS, READER):
            with self.subTest(accounts=accounts):
                self.passwd.write_bytes(ROOT)
                self.events.unlink(missing_ok=True)
                for _ in range(2):
                    result = self.run_setup(accounts)
                    self.assertEqual(result.returncode, 0, result)
                    self.assertEqual(result.stdout, b"READY\n")
                self.assertEqual(self.events.read_text().splitlines(),
                                 ["validated-before-sync", "synced-file-and-parent"] * 2)
                self.assertEqual(self.passwd.read_bytes(), (self.directory / "expected").read_bytes())

    def test_malformed_bytes_and_partial_tail_are_refused_before_mutation(self):
        row = records(OWNERS)[0][1].encode() + b"\n"
        for content in (ROOT + b"\0" * 32 + row, ROOT + row.replace(b":x:", b":x:\0"),
                        ROOT.replace(b"\n", b"\r\n"), ROOT[:-1], b"x" * (1024 * 1024 + 1)):
            with self.subTest(size=len(content), prefix=content[:24]):
                self.passwd.write_bytes(content)
                result = self.run_setup()
                self.assertNotEqual(result.returncode, 0, result)
                self.assertNotIn(b"READY", result.stdout)
                self.assertEqual(self.passwd.read_bytes(), content)
                self.assertFalse(self.events.exists())

    def test_duplicate_and_wrong_synthetic_rows_are_refused_before_mutation(self):
        first, second = [(row + "\n").encode() for _, row in records(OWNERS)]
        for content in (ROOT + first * 2 + second, ROOT + first.replace(b":1000:", b":1001:", 1),
                        ROOT + b"mount-owner:x:1000:1000::/tmp\n"):
            with self.subTest(content=content):
                self.passwd.write_bytes(content)
                result = self.run_setup()
                self.assertNotEqual(result.returncode, 0, result)
                self.assertIn(b"FIXTURE_ACCOUNT_INVALID", result.stdout)
                self.assertEqual(self.passwd.read_bytes(), content)
                self.assertFalse(self.events.exists())

    def test_failed_sync_prevents_ready_even_after_complete_account_creation(self):
        self.passwd.write_bytes(ROOT)
        result = self.run_setup(failure=True)
        self.assertNotEqual(result.returncode, 0, result)
        self.assertNotIn(b"READY", result.stdout)
        self.assertEqual(self.events.read_text(), "validated-before-sync\n")
        self.assertEqual(self.passwd.read_bytes(), (self.directory / "expected").read_bytes())

    def test_post_append_validation_rejects_new_malformed_bytes_before_sync(self):
        self.passwd.write_bytes(ROOT)
        grep = self.bin / "grep"
        grep.write_text(f"#!{sys.executable}\n" + """import os, pathlib, sys
with (pathlib.Path(os.environ['ACCOUNT_DIRECTORY']) / 'passwd').open('ab') as passwd:
    passwd.write(b'\\0')
sys.exit(1)
""")
        grep.chmod(0o755)
        result = self.run_setup()
        self.assertNotEqual(result.returncode, 0, result)
        self.assertIn(b"FIXTURE_ACCOUNT_INVALID", result.stdout)
        self.assertFalse(self.events.exists())
        self.assertNotIn(b"READY", result.stdout)

    def test_generator_refuses_ambiguous_names_and_invalid_numeric_identities(self):
        for accounts in ((), (("a;echo", 1000, 1000),), (("owner", True, 1000),),
                         (("owner", 2**32 - 1, 1000),), (("owner", -1, 1000),),
                         (("owner", 1000, 1000), ("owner", 1001, 1001))):
            with self.subTest(accounts=accounts), self.assertRaises(ValueError):
                account_userdata(accounts)

    def test_diagnostics_reports_only_known_names_and_byte_validity(self):
        rows = b"".join((row + "\n").encode() for _, row in records(OWNERS))
        self.passwd.write_bytes(ROOT + b"private-account:PRIVATE:2:2::/:/bin/sh\n" + b"\0" + rows)
        result = subprocess.run(["/bin/sh", "-c", self.script(account_diagnostics(OWNERS))],
                                capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 0, result)
        self.assertIn(b"account NULs=1 CRs=0", result.stdout)
        self.assertRegex(result.stdout, rb"synthetic account mount-owner count=[01] canonical=0")
        self.assertNotIn(b"private-account", result.stdout)
        self.assertNotIn(b"PRIVATE", result.stdout)


if __name__ == "__main__":
    unittest.main()
