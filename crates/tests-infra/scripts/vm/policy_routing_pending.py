"""Keep surviving marked guests gated when their policy listener cannot be restored."""
import copy
import contextlib
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import tempfile
import uuid

from .harness import wait_for
from .ipv6_clients import Guest
from .ipv6_snapshot import cleanup
from .policy_routing import record_transitions, rows
from .policy_routing_recovery import assert_closed_gate, set_transition
from .security import socket_process


def reserve(gateway):
    channel = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        channel.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        channel.bind((gateway, 0))
        return channel
    except BaseException:
        channel.close()
        raise


def verify(harness, fixture, routing, probe, policy_id):
    report = []
    original = harness.request("GET", f"/v1/egress/policies/{policy_id}")["policy"]
    for phase in ("c", "a"):
        catalog = None
        guest = Guest(harness, fixture, f"routing-pending-{phase}", dual=True)
        try:
            with reserve(fixture.gateway4) as blocker:
                port = blocker.getsockname()[1]
                policy = copy.deepcopy(original)
                policy["tunnels"].append({**policy["tunnels"][0],
                    "name": f"pending-{phase}", "listen_port": port})
                catalog = harness.request("POST", "/v1/egress/policies", {
                    "alias": f"routing-pending-{phase}", "policy": policy})
                harness.request("PUT", f"/v1/vms/{guest.vm}/egress-policy", {"policy_id": catalog["id"]})
                guest.start()
                probe(guest)
                token = guest.call({"kind": "identity"})["token"]
                api = harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock"
                pid = socket_process(api)
                tap = "fm" + guest.vm.replace("-", "")[:10]
                harness.stop_server()
                journal = None
                try:
                    marker = mark_pending(harness, guest.vm)
                    if phase == "c":
                        journal = catalog_journal(harness, guest.vm, api)
                    owner = set_transition(guest, phase, pending=True)
                    blocker.listen(128)
                    blocker_identity = os.fstat(blocker.fileno())
                finally:
                    harness.start_server()
                current = harness.request("GET", f"/v1/vms/{guest.vm}")
                proof = {"phase": phase, "policy_listener_port": port,
                         "same_live_process": socket_process(api) == pid,
                         "marker_retained": marker.is_file(), "error": current.get("error"),
                         "journal_written": journal is not None,
                         "current_vmm_validated": journal is not None,
                         "journal_retired": journal is not None and not journal.exists()}
                report.append(proof)
                record_transitions(harness, "pending_barriers", report)
                assert current["state"] == "running" and current.get("error"), current
                assert proof["same_live_process"] and proof["marker_retained"], proof
                if journal is not None:
                    assert proof["journal_retired"], "catalog recovery did not retire the current projection journal"
                proof["closed_gate"] = closed_gate(harness, guest, tap, owner)
                assert guest.ready() is None, "pending repair admitted guest control"
                actual = os.fstat(blocker.fileno())
                assert (actual.st_dev, actual.st_ino) == (blocker_identity.st_dev, blocker_identity.st_ino)
                assert blocker.getsockopt(socket.SOL_SOCKET, socket.SO_ACCEPTCONN) == 1
                proof["control_blocked"] = proof["blocker_preserved"] = True
                record_transitions(harness, "pending_barriers", report)
            harness.action(guest.vm, "refresh")
            wait_for("pending routing repair", guest.ready)
            current = harness.request("GET", f"/v1/vms/{guest.vm}")
            assert current["state"] == "running" and current.get("error") is None, current
            assert socket_process(api) == pid
            assert guest.call({"kind": "identity"})["token"] == token
            routing.assert_guest(guest)
            probe(guest)
            assert not marker.exists(), "successful pending repair retained its marker"
            proof["policy_restored"] = proof["marker_cleared"] = True
            record_transitions(harness, "pending_barriers", report)
        finally:
            if harness.server is None:
                harness.start_server()
            steps = [("close pending guest", guest.close)]
            if catalog:
                steps.append(("delete pending policy", lambda: harness.request(
                    "DELETE", f"/v1/egress/policies/{catalog['id']}")))
            cleanup(*steps)
    print("PASS pending routing: Creating/Active stay gated after listener failure, preserve VMM, then restore exact policy on Refresh", flush=True)


def mark_pending(harness, identifier):
    directory = harness.data / "egress-pending"
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    marker = directory / identifier
    descriptor = os.open(marker, os.O_CREAT | os.O_WRONLY | os.O_TRUNC | os.O_CLOEXEC, 0o600)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)
    return marker


def catalog_journal(harness, identifier, api):
    """Use the recorded live identity and current network projection for interrupted catalog recovery."""
    with contextlib.closing(sqlite3.connect((harness.data / "firemage.db").as_uri() + "?mode=ro",
                                          uri=True, timeout=5)) as database:
        saved = database.execute("SELECT owner_id,pid,process_start,spec FROM vms WHERE id=?",
                                 (identifier,)).fetchone()
        assert saved and saved[1] and saved[2], "pending fixture has no saved VMM identity"
        owner, pid, start, spec = saved
        resource = json.loads(spec)["network"]["network"]
        network = database.execute("SELECT owner_id,spec FROM networks WHERE id=?",
                                   (resource,)).fetchone()
    assert network and network[0] == owner, "pending fixture network ownership differs"
    assert socket_process(api) == pid, "pending fixture API socket belongs to another VMM"
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    assert fields[0] not in ("Z", "X", "x") and f"{boot}:{fields[19]}" == start, "pending fixture VMM identity changed"
    for value in (identifier, resource, owner):
        uuid.UUID(value)
    canonical = json.dumps(json.loads(network[1]), sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
    revision = hashlib.sha256(canonical).hexdigest()
    operation = str(uuid.uuid4())
    update = {"version": 1, "operation": operation, "kind": "network", "resource": resource,
              "owner": owner, "before": revision, "after": revision,
              "vms": [{"id": identifier, "pid": pid, "start": start}], "error": None}
    directory = harness.data / "catalog-updates"
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    path = directory / operation
    descriptor, temporary = tempfile.mkstemp(prefix=".update-", dir=directory)
    try:
        with os.fdopen(descriptor, "w") as output:
            os.fchmod(output.fileno(), 0o600)
            json.dump(update, output)
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary, path)
        descriptor = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)
    finally:
        Path(temporary).unlink(missing_ok=True)
    return path


def closed_gate(harness, guest, tap, owner):
    assert_closed_gate(guest, tap, owner)
    for family, key, prefix, metric in (("-4", "address", 32, 0), ("-6", "address6", 128, 1024)):
        routes = [row for row in rows(family, "route", "show", "table", str(harness.route_table))
                  if row.get("dst", "").split("/")[0] == guest.attachment[key]]
        assert len(routes) == 1, routes
        route = routes[0]
        assert route["dst"] in (guest.attachment[key], f"{guest.attachment[key]}/{prefix}"), route
        assert route.get("type") in ("unreachable", 7, "7") and int(route.get("protocol", 0)) == 242, route
        assert int(route.get("metric", 0)) == metric and not any(key in route for key in ("prefsrc", "gateway")), route
        assert route.get("dev") in (None, "lo") if family == "-6" else "dev" not in route, route
    return True
