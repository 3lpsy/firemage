"""Read actual lease snapshots while a separate SQLite writer owns the lock."""
import contextlib
import os
from pathlib import Path
import select
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from raw_usb import cases
from raw_usb.direct import DirectGuest
from vm.database import read_snapshot, wait_snapshot

SQL = "SELECT id,generation,stage FROM hardware_usb_leases WHERE vm_id=? ORDER BY id"
INITIAL = [("first", 1, "attached"), ("second", 2, "attached")]
REPLACED = [("replaced", 3, "attached"), ("second", 2, "attached")]
WRITER = """import select, sqlite3, sys
with sqlite3.connect(sys.argv[1], isolation_level=None) as db:
    db.execute('BEGIN EXCLUSIVE')
    db.execute("UPDATE hardware_usb_leases SET id='replaced',generation=3 WHERE id='first'")
    print('HELD', flush=True)
    assert select.select([sys.stdin], [], [], 20)[0], 'reader did not release writer'
    assert sys.stdin.readline().strip() == 'RELEASE'
    db.execute('COMMIT')
"""


class Writer:
    def __init__(self, database):
        self.database, self.timer = database, None

    def __enter__(self):
        self.process = subprocess.Popen([sys.executable, "-u", "-c", WRITER, str(self.database)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            assert select.select([self.process.stdout], [], [], 5)[0], "writer did not acquire lock"
            assert self.process.stdout.readline().strip() == "HELD"
            return self
        except BaseException:
            self.__exit__()
            raise

    def release(self):
        self.process.stdin.write("RELEASE\n")
        self.process.stdin.flush()

    def release_after(self, seconds):
        self.timer = threading.Timer(seconds, self.release)
        self.timer.start()

    def __exit__(self, *_error):
        if self.timer:
            self.timer.cancel()
            self.timer.join(timeout=1)
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=5)
        for stream in (self.process.stdin, self.process.stdout, self.process.stderr):
            stream.close()


class Snapshots(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.database = self.directory / "firemage.db"
        self.host = SimpleNamespace(data=self.directory)

    def create(self, mode="delete"):
        with contextlib.closing(sqlite3.connect(self.database)) as db, db:
            self.assertEqual(db.execute("PRAGMA journal_mode=" + mode).fetchone()[0], mode)
            db.execute("CREATE TABLE hardware_usb_leases (vm_id TEXT,id TEXT,generation INTEGER,stage TEXT)")
            db.executemany("INSERT INTO hardware_usb_leases VALUES (?,?,?,?)",
                           [("vm", *row) for row in INITIAL])

    def descriptors(self):
        result = []
        for path in Path("/proc/self/fd").iterdir():
            with contextlib.suppress(FileNotFoundError):
                if os.readlink(path).startswith(str(self.database)):
                    result.append(path.name)
        return result

    def test_actual_worker_lease_poll_survives_longer_than_old_single_read_budget(self):
        self.create()
        before = cases.journal(self.host, "vm")
        seen = []
        with Writer(self.database) as writer:
            writer.release_after(5.2)

            def replaced(rows):
                seen.append(rows)
                return rows if len(rows) == 2 and len({id for id, _, _ in before}
                    & {id for id, _, _ in rows}) == 1 else None

            start = time.monotonic()
            rows = cases.wait_journal("one raw worker replaced", self.host, "vm", replaced, 30)
            self.assertEqual(rows, REPLACED)
            self.assertEqual(seen, [REPLACED], "contention was supplied as a lease snapshot")
            self.assertLess(time.monotonic() - start, 30)
            writer.process.wait(timeout=5)
            self.assertEqual(writer.process.returncode, 0)
        self.assertEqual(self.descriptors(), [])

    def test_exhausted_deadline_preserves_busy_cause_and_closes_every_attempt(self):
        self.create()
        with Writer(self.database):
            start = time.monotonic()
            with self.assertRaises(TimeoutError) as caught:
                read_snapshot(self.database, SQL, ("vm",), deadline=start + 0.2)
            self.assertEqual(caught.exception.__cause__.sqlite_errorcode & 0xff, sqlite3.SQLITE_BUSY)
            self.assertGreaterEqual(time.monotonic() - start, 0.2)
            self.assertLess(time.monotonic() - start, 1)
            self.assertEqual(self.descriptors(), [])

    def test_poll_false_snapshots_share_one_deadline_and_keep_predicate_strict(self):
        self.create()
        deadlines = []

        def read(deadline):
            deadlines.append(deadline)
            return cases.journal(self.host, "vm", deadline=deadline)

        start = time.monotonic()
        with self.assertRaisesRegex(AssertionError, "never replaced"):
            wait_snapshot("never replaced", read, lambda rows: rows == REPLACED, 0.3)
        self.assertGreater(len(deadlines), 1)
        self.assertEqual(len(set(deadlines)), 1)
        self.assertLess(time.monotonic() - start, 1)
        self.assertEqual(self.descriptors(), [])

    def test_wal_returns_committed_rows_and_current_generation_after_commit(self):
        self.create("wal")
        with Writer(self.database) as writer:
            self.assertEqual(cases.journal(self.host, "vm"), INITIAL)
            writer.release()
            writer.process.wait(timeout=5)
            self.assertEqual(writer.process.returncode, 0)
            self.assertEqual(cases.journal(self.host, "vm"), REPLACED)
        self.assertEqual(self.descriptors(), [])

    def test_late_successful_query_cannot_publish_rows_after_deadline(self):
        self.create()
        connect = sqlite3.connect
        now, queried, retries = [0.0], [], []

        def complete_query():
            queried.append(True)
            now[0] = 0.4
            return 1

        def delayed(*arguments, **options):
            connection = connect(*arguments, **options)
            connection.create_function("delayed", 0, complete_query)
            return connection

        with Writer(self.database) as writer:
            def release_after_busy(seconds):
                self.assertEqual(retries, [], "writer released more than once")
                retries.append(seconds)
                writer.release()
                writer.process.wait(timeout=5)
                self.assertEqual(writer.process.returncode, 0)

            clock = SimpleNamespace(monotonic=lambda: now[0], sleep=release_after_busy)
            with patch("vm.database.time", clock), \
                 patch("vm.database.sqlite3.connect", side_effect=delayed):
                with self.assertRaises(TimeoutError) as caught:
                    read_snapshot(self.database, "SELECT delayed() FROM hardware_usb_leases LIMIT 1", (),
                                  deadline=0.3)
                self.assertEqual(caught.exception.__cause__.sqlite_errorcode & 0xff, sqlite3.SQLITE_BUSY)
            self.assertEqual(len(retries), 1, "actual BUSY must precede writer release")
            self.assertEqual(queried, [True], "successful SQL must cross the deadline")
        self.assertEqual(self.descriptors(), [])

    def test_late_truthy_predicate_cannot_publish_after_poll_deadline(self):
        self.create()
        now, seen = [0.0], []

        def reject_sleep(_seconds):
            self.fail("late predicate must fail before another poll")

        def slow(rows):
            seen.append(rows)
            now[0] = 0.08
            return rows

        clock = SimpleNamespace(monotonic=lambda: now[0], sleep=reject_sleep)
        with patch("vm.database.time", clock):
            with self.assertRaisesRegex(AssertionError, "late predicate"):
                wait_snapshot("late predicate", lambda deadline: cases.journal(self.host, "vm", deadline=deadline),
                              slow, 0.03)
        self.assertEqual(seen, [INITIAL], "predicate must receive an actual pre-deadline snapshot")
        self.assertEqual(self.descriptors(), [])

    def test_schema_and_readonly_errors_propagate_immediately_without_fake_rows(self):
        self.create()
        for query, code in (("SELECT * FROM missing", sqlite3.SQLITE_ERROR),
                            ("DELETE FROM hardware_usb_leases", sqlite3.SQLITE_READONLY)):
            with self.subTest(query=query):
                start = time.monotonic()
                with self.assertRaises(sqlite3.OperationalError) as caught:
                    read_snapshot(self.database, query, (), deadline=start + 5)
                self.assertEqual(caught.exception.sqlite_errorcode & 0xff, code)
                self.assertLess(time.monotonic() - start, 1)
                self.assertEqual(self.descriptors(), [])
        self.assertEqual(cases.journal(self.host, "vm"), INITIAL)

    def test_direct_predicate_refuses_duplicate_or_unattached_authority(self):
        guest = DirectGuest.__new__(DirectGuest)
        self.assertIsNone(guest.attached_journal([]))
        self.assertIsNone(guest.attached_journal([("lease", 3, "pending")]))
        attached = [("lease", 3, "attached")]
        self.assertEqual(guest.attached_journal(attached), attached)
        with self.assertRaises(AssertionError):
            guest.attached_journal(INITIAL)


if __name__ == "__main__":
    unittest.main()
