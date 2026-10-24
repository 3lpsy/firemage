"""Bounded read-only observations alongside the daemon's SQLite writer."""
import contextlib
from pathlib import Path
import sqlite3
import time


def read_snapshot(database, query, parameters, *, deadline):
    """Contention is unavailable evidence; only a completed query supplies rows."""
    database = Path(database)
    assert database.is_file(), database
    last = None
    while (remaining := deadline - time.monotonic()) > 0:
        try:
            with contextlib.closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True,
                                                   timeout=min(0.05, remaining))) as connection:
                with contextlib.closing(connection.execute(query, parameters)) as cursor:
                    rows = cursor.fetchall()
            if time.monotonic() >= deadline:
                break
            return rows
        except sqlite3.OperationalError as error:
            code = getattr(error, "sqlite_errorcode", None)
            if code is None or code & 0xff not in (sqlite3.SQLITE_BUSY, sqlite3.SQLITE_LOCKED):
                raise
            last = error
        time.sleep(min(0.02, max(0, deadline - time.monotonic())))
    raise TimeoutError("Timed out reading SQLite snapshot") from last


def wait_snapshot(description, read, predicate, timeout=90):
    """Every read and predicate shares the original monotonic polling deadline."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        rows = read(deadline)
        if time.monotonic() >= deadline:
            break
        result = predicate(rows)
        if time.monotonic() >= deadline:
            break
        if result:
            return result
        time.sleep(min(0.2, max(0, deadline - time.monotonic())))
    raise AssertionError(f"Timed out waiting for {description}")
