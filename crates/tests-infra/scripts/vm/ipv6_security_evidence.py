"""Bounded evidence for one raw-packet assertion; collection never replaces its failure."""
import base64
from contextlib import contextmanager
import json
import os
import selectors
import struct
import subprocess
import time
import urllib.request

from .network_monitor import summary

MAX_TABLE = 256 * 1024
MAX_REPORT = 2 * 1024 * 1024
MAX_PCAP = 4 * 1024 * 1024
MAX_PASSED_REPORT = 16 * 1024
MAX_PASSED_PROBES = 7
READ_TIMEOUT = 3


def _attempt(receipt, label, function):
    try:
        return function()
    except Exception as error:
        receipt["diagnostic_errors"].append(f"{label}: {type(error).__name__}: {error}"[:512])
        return None


def _json_command(*arguments):
    deadline, data = time.monotonic() + READ_TIMEOUT, bytearray()
    with subprocess.Popen(arguments, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
        try:
            os.set_blocking(process.stdout.fileno(), False)
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                while True:
                    remaining = deadline - time.monotonic()
                    assert remaining > 0 and selector.select(remaining), "diagnostic command timed out"
                    chunk = os.read(process.stdout.fileno(), min(65536, MAX_TABLE + 1 - len(data)))
                    if not chunk:
                        break
                    data.extend(chunk)
                    assert len(data) <= MAX_TABLE, "diagnostic command output exceeded limit"
            remaining = deadline - time.monotonic()
            assert remaining > 0 and process.wait(timeout=remaining) == 0, "diagnostic command failed"
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=1)
    return json.loads(data)


def _summary(guest):
    harness = guest.harness
    request = urllib.request.Request(harness.base + f"/v1/vms/{guest.vm}/network/summary",
                                     headers={"Authorization": f"Bearer {harness.token}"})
    with harness.opener.open(request, timeout=READ_TIMEOUT) as response:
        data = response.read(MAX_TABLE + 1)
    assert len(data) <= MAX_TABLE, "diagnostic summary exceeded limit"
    return json.loads(data)


def _snapshot(guest, receipt):
    tap = "fm" + guest.vm.replace("-", "")[:10]
    readings = {"observed_at_ns": time.time_ns()}
    for label, function in [
        ("summary", lambda: _summary(guest)),
        ("routes", lambda: _json_command("ip", "-j", "-N", "-6", "route", "show", "table", "all", "dev", tap)),
        ("neighbors", lambda: _json_command("ip", "-j", "-6", "neigh", "show", "dev", tap)),
    ]:
        readings[label] = _attempt(receipt, label, function)
    readings["nft_tables"] = {}
    for family, name in [("netdev", tap), ("inet", tap + "services"), ("inet", tap + "icmp")]:
        readings["nft_tables"][f"{family}/{name}"] = _attempt(receipt, name,
            lambda: _json_command("nft", "-j", "list", "table", family, name))
    return readings


def _pcap_matches(data, frames, start_ns, end_ns):
    assert len(data) >= 24, "truncated pcap global header"
    formats = {b"\xd4\xc3\xb2\xa1": ("<", 1000), b"\xa1\xb2\xc3\xd4": (">", 1000),
               b"\x4d\x3c\xb2\xa1": ("<", 1), b"\xa1\xb2\x3c\x4d": (">", 1)}
    assert data[:4] in formats, "unsupported pcap format"
    order, scale = formats[data[:4]]
    major, minor, _, _, snaplen, linktype = struct.unpack(order + "HHIIII", data[4:24])
    assert (major, minor) == (2, 4) and linktype == 1, "pcap must contain Ethernet records"
    expected = [base64.b64decode(frame, validate=True) for frame in frames]
    offset, matches = 24, []
    while offset < len(data):
        assert offset + 16 <= len(data), "truncated pcap record header"
        seconds, fraction, captured, original = struct.unpack(order + "IIII", data[offset:offset + 16])
        offset += 16
        assert fraction * scale < 1_000_000_000, "invalid pcap timestamp"
        assert captured <= snaplen and captured <= original and offset + captured <= len(data), "truncated pcap frame"
        stamp = seconds * 1_000_000_000 + fraction * scale
        frame = data[offset:offset + captured]
        if captured == original and start_ns <= stamp <= end_ns:
            matches.extend({"frame_index": index, "observed_at_ns": stamp}
                           for index, wanted in enumerate(expected) if frame == wanted)
            matches = matches[:128]
        offset += captured
    return matches


def _capture(guest, receipt, path):
    harness = guest.harness
    request = urllib.request.Request(harness.base + f"/v1/vms/{guest.vm}/network/pcap",
                                     headers={"Authorization": f"Bearer {harness.token}"})
    with harness.opener.open(request, timeout=5) as response:
        data = response.read(MAX_PCAP + 1)
    # Preserve obtained bytes before parsing, including malformed or truncated captures.
    path.write_bytes(data[:MAX_PCAP])
    receipt["pcap"] = {"file": path.name, "bytes": min(len(data), MAX_PCAP),
                       "match_limit": 128,
                       "meaning": "Exact frames observed during this probe; absence is inconclusive."}
    assert len(data) <= MAX_PCAP, "pcap exceeded diagnostic limit"
    receipt["pcap"]["matches"] = _pcap_matches(data, receipt["frames"],
        receipt["probe_started_at_ns"], receipt["probe_finished_at_ns"])


def _report_bytes(receipt):
    data = json.dumps(receipt, indent=2).encode()
    if len(data) > MAX_REPORT:
        receipt["diagnostic_errors"].append("report limit exceeded; raw nft snapshots omitted")
        for stage in ("before", "after"):
            if receipt.get(stage):
                receipt[stage].pop("nft_tables", None)
        data = json.dumps(receipt, indent=2).encode()
    assert len(data) <= MAX_REPORT, "diagnostic report exceeded limit"
    return data


def _save(receipt, path):
    path.write_bytes(_report_bytes(receipt))


def _retain(guest, receipt):
    retained = getattr(guest, "security_probes", None)
    if retained is None:
        retained = guest.security_probes = {"passed": [], "passed_omitted": 0, "failure": None}
    compact = {key: receipt[key] for key in ("probe", "vm", "verified", "probe_started_at_ns",
               "probe_finished_at_ns", "frames", "failure") if key in receipt}
    compact["diagnostic_errors"] = receipt["diagnostic_errors"][:8]
    compact["denied_packets"] = {
        "before": receipt["before_summary"].get("denied_packets"),
        "last": receipt["last_summary"].get("denied_packets"),
        "after": ((receipt.get("after") or {}).get("summary") or {}).get("denied_packets"),
    }
    try:
        data = json.dumps(compact, indent=2).encode() if receipt["verified"] else _report_bytes(receipt)
        assert len(data) <= (MAX_PASSED_REPORT if receipt["verified"] else MAX_REPORT), "retained probe exceeded limit"
        value = json.loads(data)
    except Exception as error:
        value = {"probe": receipt["probe"], "verified": receipt["verified"],
                 "failure": receipt.get("failure"),
                 "diagnostic_errors": [f"retention: {type(error).__name__}: {error}"[:512]]}
    if receipt["verified"]:
        retained["passed"].append(value)
        if len(retained["passed"]) > MAX_PASSED_PROBES:
            retained["passed"].pop(0)
            retained["passed_omitted"] += 1
    else:
        retained["failure"] = value


def write_acceptance_report(report, guests, path):
    # The CI collector retains this acceptance report; separate probe files stay local.
    for guest in guests:
        report.setdefault(guest.vm, {})["security_probes"] = getattr(guest, "security_probes", None)
    path.write_text(json.dumps(report))


@contextmanager
def probe(guest, label, frames, before):
    index = getattr(guest, "security_probe_index", 0)
    guest.security_probe_index = index + 1
    path = guest.harness.results / f"ipv6-security-{guest.vm}-{index}.json"
    receipt = {"probe": label, "vm": guest.vm, "frames": frames, "before_summary": before,
               "last_summary": before, "diagnostic_errors": [], "verified": False}
    receipt["before"] = _attempt(receipt, "before snapshot", lambda: _snapshot(guest, receipt))
    receipt["probe_started_at_ns"] = time.time_ns()
    try:
        yield receipt
        receipt["verified"] = True
    except BaseException as error:
        receipt["failure"] = f"{type(error).__name__}: {error}"[:1024]
        raise
    finally:
        receipt["probe_finished_at_ns"] = time.time_ns()
        receipt["after"] = _attempt(receipt, "after snapshot", lambda: _snapshot(guest, receipt))
        if not receipt["verified"]:
            _attempt(receipt, "pcap", lambda: _capture(guest, receipt, path.with_suffix(".pcap")))
        _attempt(receipt, "report write", lambda: _save(receipt, path))
        _attempt(receipt, "report retention", lambda: _retain(guest, receipt))
        if receipt["diagnostic_errors"]:
            try:
                print(f"IPv6 diagnostic errors for {label}: {receipt['diagnostic_errors']}", flush=True)
            except OSError:
                pass


def is_denied(guest, receipt):
    receipt["last_summary"] = summary(guest.harness, guest.vm)
    return receipt["last_summary"]["denied_packets"] > receipt["before_summary"]["denied_packets"]
