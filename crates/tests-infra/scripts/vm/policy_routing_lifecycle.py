"""Separate installations share exact guest routing without sharing lifecycle ownership."""
import concurrent.futures
import copy
import http.client
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess
import uuid

from .harness import Harness, wait_for
from .ipv6_clients import Guest, request
from .ipv6_snapshot import cleanup
from .policy_routing import routing_policy, rows
from .security import unused_identity_range


def verify(harness, fixture, routing, survivors, probe):
    secondary = Harness(listen="::1")
    secondary.results = harness.results / "routing-secondary"
    secondary.cgroup_parent += "-secondary"
    base, length = unused_identity_range(2 * harness.uid_count)
    candidates = (base, base + length // 2)
    secondary.uid_base = next(candidate for candidate in candidates
        if candidate + secondary.uid_count <= harness.uid_base
        or candidate >= harness.uid_base + harness.uid_count)
    entered, primary, other = False, None, None
    evidence = {"scenarios": []}
    try:
        secondary.__enter__()
        entered = True
        second_fixture = copy.copy(fixture)
        second_fixture.harness = secondary
        second_fixture.disk = secondary.directory / "routing-rootfs.ext4"
        shutil.copyfile(fixture.disk, second_fixture.disk)
        second_fixture.pool4, second_fixture.gateway4 = "198.19.254.0/24", "198.19.254.1"
        second_fixture.pool6 = f"{fixture.prefix}:11::/64"
        second_fixture.gateway6 = f"{fixture.prefix}:11::1"
        secondary.request("PUT", "/v1/secrets/ipv6-egress-key", {"value": "ipv6-fixture-credential"})
        primary = Guest(harness, fixture, "routing-concurrent-primary", dual=True)
        other = Guest(secondary, second_fixture, "routing-concurrent-secondary", dual=True)
        for guest in (primary, other):
            policy = routing_policy(guest.fixture)
            catalog = guest.harness.request("POST", "/v1/egress/policies", {
                "alias": "routing-installation-proof", "policy": policy})
            guest.harness.request("PUT", f"/v1/vms/{guest.vm}/egress-policy", {"policy_id": catalog["id"]})
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as executor:
            starts = [executor.submit(guest.start) for guest in (primary, other)]
            for started in starts:
                started.result(timeout=120)
        for guest in (*survivors, primary, other):
            routing.assert_guest(guest)
            probe(guest)
        tokens = {guest.vm: guest.call({"kind": "identity"})["token"] for guest in (*survivors, other)}
        primary.close()
        primary = None
        for guest in (*survivors, other):
            routing.assert_guest(guest)
            assert guest.call({"kind": "identity"})["token"] == tokens[guest.vm]
            probe(guest)
        evidence["scenarios"].append("concurrent starts and independent Stop preserve both families")
        live_orphan(secondary, other, evidence)
        changed_tuple_dispose(secondary, other, evidence)
        other = None
        for guest in survivors:
            routing.assert_guest(guest)
            assert guest.call({"kind": "identity"})["token"] == tokens[guest.vm]
            probe(guest)
        evidence["scenarios"].append("changed-config disposal preserves the other installation")
        evidence["complete"] = True
    finally:
        steps = []
        if primary:
            steps.append(("close concurrent primary", primary.close))
        if other and secondary.server is not None:
            steps.append(("close concurrent secondary", other.close))
        # Harness enter performs its own failure cleanup; do not dispose a second time.
        if entered:
            steps.append(("dispose secondary installation", lambda: secondary.__exit__(None, None, None)))
        (harness.results / "routing-installations.json").write_text(json.dumps(evidence, indent=2))
        cleanup(*steps)
    print("PASS policy routing: concurrent installations, shared family references, independent Stop, old-tuple direct disposal", flush=True)


def live_orphan(harness, guest, evidence):
    guest.policy({"mode": "unrestricted"})
    for identifier in list(guest.maps):
        guest.remove(identifier)
    address = guest.attachment["address6"]
    token = request(address, 10080, {"kind": "identity"})["token"]
    tap = "fm" + guest.vm.replace("-", "")[:10]
    alias = Path("/sys/class/net", tap, "ifalias").read_text()
    harness.stop_server()
    try:
        # Simulate loss of this disposable row while retaining its tagged VMM/socket/files.
        identifier = str(uuid.UUID(guest.vm))
        with sqlite3.connect(harness.data / "firemage.db") as database:
            assert database.execute("DELETE FROM vms WHERE id = ?", (identifier,)).rowcount == 1
    finally:
        harness.start_server()
    def ready():
        try:
            return request(address, 10080, {"kind": "identity"})
        except (OSError, AssertionError, http.client.HTTPException):
            return None
    recovered = wait_for("live orphan network recovery", ready)
    assert recovered["token"] == token, "orphan recovery rebooted the guest"
    assert Path("/sys/class/net", tap, "ifalias").read_text() == alias
    evidence["scenarios"].append("verified live orphan keeps its routing and workload")


def changed_tuple_dispose(harness, guest, evidence):
    tap = "fm" + guest.vm.replace("-", "")[:10]
    alias = Path("/sys/class/net", tap, "ifalias").read_text().strip()
    assert alias.split("|")[3:5] == [str(harness.route_table), str(harness.rule_priority)], alias
    harness.stop_server()
    original = harness.data.stat()
    arguments = list(harness.runtime_arguments())
    arguments[arguments.index("--network-route-table") + 1] = "61823"
    arguments[arguments.index("--network-rule-priority") + 1] = "101"
    with (harness.results / "changed-tuple-dispose.log").open("wb") as output:
        result = subprocess.run([harness.binary, "direct", "--data-dir", harness.data,
            *arguments, "dispose", "--yes", "--force"], env=harness.env,
            stdout=output, stderr=output, timeout=180)
    assert result.returncode == 0, (harness.results / "changed-tuple-dispose.log").read_text()
    assert not harness.data.exists() and not Path("/sys/class/net", tap).exists()
    for family in ("-4", "-6"):
        assert not rows(family, "route", "show", "table", "61823")
        assert not any(row["priority"] == 101 for row in rows(family, "rule", "show"))
    evidence["disposed_identity"] = {"device": original.st_dev, "inode": original.st_ino,
                                    "old_alias": alias, "override_table_unused": True}
