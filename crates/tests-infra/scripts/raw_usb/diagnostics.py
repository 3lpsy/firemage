"""Retain bounded raw USB evidence before lifecycle cleanup removes its source."""
import contextlib
import json
import os
import sqlite3

from vm.logs import preserve


def database(data, vm):
    with contextlib.closing(sqlite3.connect((data / "firemage.db").as_uri() + "?mode=ro",
                                            uri=True, timeout=1)) as db:
        db.row_factory = sqlite3.Row
        row = db.execute("SELECT revision,pending,error FROM vm_hardware WHERE vm_id=?", (vm,)).fetchone()
        leases = db.execute("SELECT id,generation,stage,error FROM hardware_usb_leases WHERE vm_id=? LIMIT 16", (vm,))
        result = {"hardware": dict(row) if row else None, "leases": [dict(row) for row in leases]}
        events = db.execute("SELECT detail FROM hardware_events WHERE vm_id=? ORDER BY id DESC LIMIT 32", (vm,))
        result["events"] = [json.loads(row[0]) for row in events]
        return result


def record_failure(fixture, primary):
    evidence = {"error": str(primary)[:4096], "guests": []}
    fixture.report["failure"] = evidence
    try:
        with (fixture.harness.results / "vm-server.log").open("rb") as log:
            log.seek(max(0, log.seek(0, os.SEEK_END) - 16384))
            evidence["daemon_log"] = log.read(16384).decode(errors="replace")
    except Exception as error:
        evidence["daemon_log_error"] = str(error)[:1024]
    try:
        preserve(fixture.harness.data, fixture.harness.results)
    except Exception as error:
        evidence["logs_error"] = str(error)[:1024]
    for guest in fixture.guests:
        if guest.vm is None:
            continue
        item = {"vm": guest.vm}
        evidence["guests"].append(item)
        for name, read in (("host", lambda: database(guest.data, guest.vm)),
                           ("guest", lambda: guest.call({"op": "diagnostics"}, allow_error=True, timeout=5))):
            try:
                item[name] = read()
            except Exception as error:
                item[name + "_error"] = str(error)[:1024]
