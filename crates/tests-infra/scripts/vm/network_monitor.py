"""Network monitoring acceptance: redacted proxy rows, nflog drops, DNS/SNI decoding,
export, run totals, the traffic aggregate, the pcap ring cap, clearing (409 while live),
Persistent boot/stop markers and daemon restart recovery."""
import contextlib
import json
import socket
import struct
import threading
import time
import urllib.request

from .egress import Fixture
from .harness import wait_for

MIB = 1024 * 1024
QNAME = "example.test"
METADATA = {"network": True, "level": "metadata"}
PERSISTENT_SCRIPT = """set -eu
printf 'FIREMAGE_MONITOR_READY\\n'
sleep 600
"""


def events(harness, vm, **query):
    """List monitoring rows; without `run` the whole history is read."""
    params = "&".join(f"{key}={value}" for key, value in query.items() if value is not None)
    return harness.request("GET", f"/v1/vms/{vm}/network?{params}")["events"]


def summary(harness, vm, run=None):
    return harness.request("GET", f"/v1/vms/{vm}/network/summary" + (f"?run={run}" if run else ""))


def detail(event, key):
    return (event.get("detail") or {}).get(key)


def await_rows(harness, vm, description, keep, **query):
    """Poll the event list until a row satisfies `keep`; rows land asynchronously."""
    return wait_for(description, lambda: [e for e in events(harness, vm, limit=1000, **query) if keep(e)] or None, timeout=30)


def rows_above(harness, vm, floor):
    # Flow buckets close after 60 seconds plus 5 seconds of grace, then reader/writer ticks.
    return wait_for(f"{vm} rows above {floor}", lambda: (s := summary(harness, vm))["rows"] > floor and s, timeout=90)


def expect_status(harness, method, path, body, code):
    """The harness raises on any error status; keep the one this step expects."""
    try:
        harness.request(method, path, body)
    except AssertionError as error:
        assert f": HTTP {code}:" in str(error), error
        return
    raise AssertionError(f"{method} {path} succeeded; expected HTTP {code}")


def run_totals(harness, vm, run):
    """The History NETWORK column: per-run rows and pcap bytes from the runs API."""
    record = next(r for r in harness.runs(vm) if r["id"] == run)
    return record["network_rows"], record["network_bytes"]


def export_lines(harness, vm, run, **query):
    params = "&".join(f"{key}={value}" for key, value in query.items())
    body = download(harness, f"/v1/vms/{vm}/network/export?run={run}&{params}").decode()
    return [json.loads(line) for line in body.splitlines() if line]


def evidence(harness, vms):
    """Keep each monitored VM's summary and rows beside the guest logs when results are retained."""
    if not harness.results.exists():
        return
    for vm in vms:
        with contextlib.suppress(Exception):
            report = {"summary": summary(harness, vm), "events": events(harness, vm, limit=1000)}
            path = harness.results / f"network-{vm}.json"
            path.write_text(json.dumps(report, indent=1))
            path.chmod(0o644)


def download(harness, path):
    request = urllib.request.Request(harness.base + path, headers={"Authorization": f"Bearer {harness.token}"})
    with harness.opener.open(request, timeout=60) as response:
        return response.read()


def parse_pcap(data):
    """Walk a classic pcap (either byte order): 24-byte header, then 16-byte record headers."""
    assert len(data) >= 24, "pcap shorter than its global header"
    order = {b"\xa1\xb2\xc3\xd4": ">", b"\xd4\xc3\xb2\xa1": "<"}.get(data[:4])
    assert order, f"unexpected pcap magic {data[:4].hex()}"
    offset, records = 24, 0
    while offset < len(data):
        assert offset + 16 <= len(data), "truncated pcap record header"
        _, _, captured, _ = struct.unpack(order + "IIII", data[offset:offset + 16])
        offset += 16 + captured
        records += 1
    assert offset == len(data), "trailing bytes after the last pcap record"
    return records


class Responder:
    """UDP DNS server on the dummy interface: answers A queries with its own address, so
    guest lookups never leave the host."""

    def __init__(self, address):
        self.address, self.queries, self.done = address, [], False
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)

    def __enter__(self):
        self.sock.bind((self.address, 53))
        self.sock.settimeout(0.5)
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()
        return self

    def serve(self):
        while not self.done:
            try:
                data, peer = self.sock.recvfrom(512)
            except socket.timeout:
                continue
            except OSError:
                return
            if len(data) < 17:
                continue
            question = data[12:]
            end = question.index(b"\x00") + 5
            wants_a = question[end - 4:end - 2] == b"\x00\x01"
            self.queries.append(question[:end - 5])
            answer = b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04" + socket.inet_aton(self.address) if wants_a else b""
            header = data[:2] + b"\x81\x80\x00\x01" + (b"\x00\x01" if wants_a else b"\x00\x00") + b"\x00\x00\x00\x00"
            with contextlib.suppress(OSError):
                self.sock.sendto(header + question[:end] + answer, peer)

    def __exit__(self, *_):
        self.done = True
        self.thread.join(timeout=5)
        self.sock.close()


def network_monitoring(harness):
    first_vm = len(harness.vms)
    monitored = []
    try:
        with Fixture(harness, "monitoring-acceptance", prefix="fmn", low=220, span=20) as fx:
            unrestricted = open_network(harness, fx)
            with Responder(fx.target) as dns:
                monitored.append(proxied_job(harness, fx))
                monitored.append(unrestricted_guest(harness, fx, unrestricted, dns))
                vm, run = pcap_ring(harness, fx)
                monitored.append(vm)
                clear(harness, monitored, vm, run)
                monitored.append(persistent_markers(harness, unrestricted))
                monitored.append(restart_recovery(harness, fx, unrestricted))
                monitored.append(live_monitoring(harness, fx, unrestricted))
    finally:
        evidence(harness, harness.vms[first_vm:])


def open_network(harness, fx):
    name, third = "monitoring-unrestricted", fx.suffix + 15
    harness.request("POST", "/v1/networks", {
        "name": name, "subnet": f"198.19.{third}.0/24", "gateway": f"198.19.{third}.1",
        "policy": {"mode": "unrestricted"},
    })
    harness.networks.append(name)
    return name


def attach(harness, network):
    return harness.request("GET", f"/v1/networks/{network}/suggestion")


def proxied_job(harness, fx):
    script = f"""set -eu
curl -fsS --max-time 10 -H 'Authorization: guest-sent-value' http://{fx.target}:{fx.plain_port}/allowed > /firemage/output/http
grep -qx 'egress-origin-ok' /firemage/output/http
[ "$(curl -sS --max-time 10 -X POST -o /dev/null -w '%{{http_code}}' https://{fx.target}:{fx.tls_port}/allowed)" = 403 ]
timeout 5 nslookup {QNAME} 8.8.8.8 >/dev/null 2>&1 || true
printf '\\000\\377binary-tunnel\\001' > /firemage/output/tunnel-input
(timeout 3 nc {fx.gateway} 19090 < /firemage/output/tunnel-input || true) > /firemage/output/tunnel-output
cmp /firemage/output/tunnel-input /firemage/output/tunnel-output
printf 'network-monitor-ok\\n' > /firemage/output/result
"""
    vm = harness.define("monitored-egress", script, kind="job", network=fx.attachment("02:fc:00:00:00:14"),
                        egress=fx.policy, monitoring=METADATA)
    harness.action(vm, "start")
    harness.state(vm, "stopped", timeout=120)
    assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
    run = harness.runs(vm)[0]["id"]
    allowed = await_rows(harness, vm, "allowed GET row", lambda e: e["method"] == "GET"
                         and e["verdict"] == "allowed" and e["status"] == 200, run=run, kind="http")
    # Headers are snapshotted before injection: the guest's own Authorization value is masked.
    headers = {key.lower(): value for key, value in (allowed[0].get("headers") or {}).items()}
    assert headers.get("authorization") == "<redacted>", allowed[0]
    http = events(harness, vm, run=run, kind="http", limit=1000)
    assert "guest-proxy-test-secret" not in json.dumps(http), "monitoring rows leaked an injected secret"
    denied = [e for e in http if e["method"] == "POST" and e["verdict"] == "denied"]
    assert denied and denied[0]["reason"], http
    await_rows(harness, vm, "nflog DNS drop", lambda e: e.get("dst_port") == 53, run=run, kind="drop", verdict="denied")
    # Flows into the gateway proxy are proxied, never allowed: the Proxy tab holds the verdict.
    await_rows(harness, vm, "proxied flow", lambda e: e.get("dst_port") == 3128, run=run, kind="flow", verdict="proxied")
    assert not any(e.get("dst_port") == 3128 for e in events(harness, vm, run=run, kind="flow", verdict="allowed", limit=1000))
    await_rows(harness, vm, "tunnel row", lambda e: e["bytes_in"] > 0 and e["bytes_out"] > 0
               and detail(e, "name") == "echo", run=run, kind="tunnel")
    totals = summary(harness, vm, run)
    assert totals["rows"] > 0, totals
    # Verdict totals exclude marker rows (a `dropped` marker can land on any run).
    assert sum(totals["by_kind"].values()) == totals["rows"], totals
    assert sum(totals["by_verdict"].values()) == totals["rows"] - totals["markers"], totals
    assert totals["denied_packets"] > 0 and totals["allowed_bytes"] > 0 and not totals["active"], totals
    # The stopped run's totals are the History NETWORK column; no pcap at the metadata level.
    assert run_totals(harness, vm, run) == (totals["rows"], 0), (harness.runs(vm), totals)
    assert totals["pcap_bytes"] == 0 and not (harness.data / "vms" / vm / "runs" / run / "network.pcap").exists()
    # Export is one JSON object per line with the same redaction as the list.
    exported = export_lines(harness, vm, run, kind="http")
    assert len(exported) == len(http) and {e["id"] for e in exported} == {e["id"] for e in http}, exported
    assert "guest-proxy-test-secret" not in json.dumps(exported)
    # The Networks page aggregate: this run's rows and denied packets under its network.
    until = int(time.time() * 1000) + 60_000
    traffic = harness.request("GET", f"/v1/networks/{fx.network}/traffic?since=0&until={until}")
    mine = next((row for row in traffic["vms"] if row["id"] == vm), None)
    assert mine and mine["rows"] == totals["rows"] and mine["denied"] > 0, traffic
    assert traffic["denied"] >= mine["denied"] and traffic["top_destinations"], traffic
    print("PASS network monitoring: redacted proxy rows, denied POST with reason, nflog DNS drop, tunnel byte counts, "
          "export, run totals, traffic aggregate", flush=True)
    return vm


def unrestricted_guest(harness, fx, network, dns):
    script = f"""set -eu
curl -ksS --max-time 10 --resolve {QNAME}:{fx.tls_port}:{fx.target} -o /dev/null https://{QNAME}:{fx.tls_port}/
timeout 5 nslookup {QNAME} {fx.target} > /firemage/output/dns 2>&1 || true
printf 'FIREMAGE_MONITOR_PROBE\\n'
sleep 10
printf 'unrestricted-ok\\n' > /firemage/output/result
"""
    vm = harness.define("monitored-unrestricted", script, kind="job", network=attach(harness, network), monitoring=METADATA)
    guest = harness.request("GET", f"/v1/vms/{vm}")["spec"]["network"]["address"]
    harness.action(vm, "start")
    wait_for("unrestricted guest probe window", lambda: "FIREMAGE_MONITOR_PROBE" in harness.console(vm))
    # A live run refuses to be cleared, by run and as the whole VM.
    live = harness.runs(vm)[0]["id"]
    expect_status(harness, "POST", f"/v1/vms/{vm}/network/clear", {"run": live}, 409)
    expect_status(harness, "POST", f"/v1/vms/{vm}/network/clear", {}, 409)
    assert summary(harness, vm, live)["active"], "live run summary is not active"
    # Per-rule counters are live only; they must show up while the run captures.
    wait_for("live rule counters", lambda: summary(harness, vm, live)["rule_counters"] or None, timeout=60)
    # A closed guest port from the host must show up in counters only, never as a row.
    with contextlib.suppress(OSError):
        socket.create_connection((guest, 9), timeout=3).close()
    harness.state(vm, "stopped")
    assert harness.output(vm, "result") == b"unrestricted-ok\n", harness.console(vm)
    assert dns.queries, "guest DNS query never reached the host responder"
    run = harness.runs(vm)[0]["id"]
    await_rows(harness, vm, "decoded DNS row", lambda e: e.get("host") == QNAME, run=run, kind="dns")
    await_rows(harness, vm, "SNI flow row", lambda e: e.get("host") == QNAME, run=run, kind="flow")
    totals = summary(harness, vm, run)
    # Stopped runs keep persisted traffic totals and rule counters.
    assert totals["denied_packets"] > 0, totals
    assert not any(e.get("dst_port") == 9 for e in events(harness, vm, run=run, limit=1000)), "host probe became a row"
    print("PASS network monitoring: unrestricted DNS qname and SNI decoding, live clear refused, host probe counted only", flush=True)
    return vm


def pcap_ring(harness, fx):
    # 4 MiB of full-payload frames one way exceeds the harness's 2 MiB ring on its own.
    script = f"""set -eu
head -c {4 * MIB} /dev/zero | (timeout 30 nc {fx.gateway} 19090 || true) | wc -c > /firemage/output/echoed
"""
    vm = harness.define("monitored-pcap", script, kind="job", network=fx.attachment("02:fc:00:00:00:15", host=3), egress=fx.policy)
    harness.request("POST", f"/v1/vms/{vm}/actions", {
        "action": "start", "overrides": {"monitoring": {"network": True, "level": "pcap"}},
    })
    harness.state(vm, "stopped", timeout=120)
    assert int(harness.output(vm, "echoed")) > 0, harness.console(vm)
    run = harness.runs(vm)[0]["id"]
    totals = wait_for("pcap bytes", lambda: (s := summary(harness, vm, run))["pcap_bytes"] > 0 and s, timeout=30)
    assert totals["pcap_cap"] == 2 * MIB and totals["pcap_bytes"] <= 2 * MIB, totals
    directory = harness.data / "vms" / vm / "runs" / run
    files = [directory / "network.pcap", directory / "network.pcap.1"]
    assert all(path.is_file() for path in files), sorted(p.name for p in directory.iterdir())
    assert sum(path.stat().st_size for path in files) <= 2 * MIB, [path.stat().st_size for path in files]
    records = parse_pcap(download(harness, f"/v1/vms/{vm}/network/pcap?run={run}"))
    assert records > 0
    assert run_totals(harness, vm, run) == (totals["rows"], totals["pcap_bytes"]), (harness.runs(vm), totals)
    print(f"PASS network monitoring: pcap run override, two-file ring within cap, download parses ({records} records), "
          "run totals", flush=True)
    return vm, run


def clear(harness, monitored, vm, run):
    directory = harness.data / "vms" / vm / "runs" / run
    result = harness.request("POST", f"/v1/vms/{vm}/network/clear", {"run": run})
    assert result["deleted"] > 0 and result["pcap_removed"], result
    assert events(harness, vm, run=run, limit=1000) == []
    assert not any(directory.glob("network.pcap*")), sorted(p.name for p in directory.iterdir())
    assert run_totals(harness, vm, run) == (0, 0), harness.runs(vm)
    assert summary(harness, vm, run)["rows"] == 0
    expect_status(harness, "POST", f"/v1/vms/{vm}/network/clear", {"run": "../x"}, 400)
    result = harness.request("POST", "/v1/network-events/clear")
    assert result["deleted"] >= 0, result
    for other in monitored:
        assert events(harness, other, limit=1000) == [], other
    print("PASS network monitoring: per-run clear with pcap removal, admin global clear", flush=True)


def persistent_markers(harness, network):
    vm = harness.define("monitored-persistent", PERSISTENT_SCRIPT, kind="persistent",
                        network=attach(harness, network), monitoring=METADATA)

    def markers(kind):
        return [e for e in events(harness, vm, kind="marker", limit=1000) if detail(e, "kind") == kind]
    for cycle in (1, 2):
        harness.action(vm, "start")
        wait_for(f"boot marker {cycle}", lambda: len(markers("boot")) == cycle, timeout=60)
        wait_for("persistent guest ready", lambda: "FIREMAGE_MONITOR_READY" in harness.console(vm))
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        wait_for(f"stop marker {cycle}", lambda: len(markers("stop")) == cycle, timeout=30)
    assert len(markers("boot")) == 2 and len(markers("stop")) == 2, events(harness, vm, kind="marker", limit=1000)
    # One history: the whole-VM read is the same rows the History-less Persistent page shows.
    assert summary(harness, vm)["rows"] >= 4 and not summary(harness, vm)["active"]
    result = harness.request("POST", f"/v1/vms/{vm}/network/clear", {})
    assert result["deleted"] >= 4 and not result["pcap_removed"], result
    assert events(harness, vm, limit=1000) == []
    print("PASS network monitoring: Persistent VM keeps one history with two boot and two stop markers, whole-VM clear", flush=True)
    return vm


def restart_recovery(harness, fx, network):
    script = f"""set -eu
printf 'FIREMAGE_MONITOR_READY\\n'
while :; do curl -sS --max-time 3 -o /dev/null http://{fx.target}:{fx.plain_port}/ || true; sleep 1; done
"""
    vm = harness.define("monitored-restart", script, kind="persistent",
                        network=attach(harness, network), monitoring=METADATA)
    harness.action(vm, "start")
    before = rows_above(harness, vm, 2)
    def boot_markers():
        return [e for e in events(harness, vm, kind="marker", limit=1000) if detail(e, "kind") == "boot"]
    assert len(boot_markers()) == 1, boot_markers()
    expect_status(harness, "POST", f"/v1/vms/{vm}/network/clear", {}, 409)
    harness.stop_server()
    harness.start_server()
    harness.state(vm, "running", timeout=20)
    wait_for("recovered network capture active", lambda: summary(harness, vm)["active"], timeout=10)
    assert len(boot_markers()) == 1, boot_markers()
    after = rows_above(harness, vm, before["rows"] + 2)
    assert after["active"], after
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    harness.action(vm, "start")
    wait_for("second actual boot marker", lambda: len(boot_markers()) == 2, timeout=30)
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    print(f"PASS network monitoring: rows across daemon restart ({before['rows']} -> {after['rows']}), "
          "no extra boot marker, actual guest restart adds one", flush=True)
    return vm


def live_monitoring(harness, fx, network):
    """Start unmonitored, change capture levels on one boot, then preserve finished Job settings."""
    script = f"""set -eu
printf 'FIREMAGE_MONITOR_READY\\n'
while :; do curl -sS --max-time 3 -o /dev/null http://{fx.target}:{fx.plain_port}/ || true; sleep 1; done
"""
    vm = harness.define("monitoring-live", script, kind="job", network=attach(harness, network))
    harness.action(vm, "start")
    wait_for("unmonitored guest ready", lambda: "FIREMAGE_MONITOR_READY" in harness.console(vm))
    run = harness.runs(vm)[0]["id"]
    before = harness.request("GET", f"/v1/vms/{vm}")
    assert not summary(harness, vm)["active"]

    def update(setting):
        result = harness.request("PATCH", f"/v1/vms/{vm}/monitoring", setting)
        assert result["state"] == "running", result
        assert harness.runs(vm)[0]["id"] == run, "monitoring edit started another Job run"
        if "pid" in before:
            assert result.get("pid") == before["pid"], "monitoring edit restarted the VMM"
        observed = summary(harness, vm)
        assert observed["enabled"] == setting["network"] and observed["active"] == setting["network"], observed
        return observed

    pcap = {"network": True, "level": "pcap"}
    update(pcap)
    wait_for("live pcap packets", lambda: summary(harness, vm)["pcap_bytes"] > 24, timeout=15)
    first_pcap = download(harness, f"/v1/vms/{vm}/network/pcap?run={run}")
    first_totals = update(METADATA)
    assert download(harness, f"/v1/vms/{vm}/network/pcap?run={run}").startswith(first_pcap)
    update(pcap)
    wait_for("resumed pcap packets", lambda: summary(harness, vm)["pcap_bytes"] > len(first_pcap), timeout=15)
    retained = download(harness, f"/v1/vms/{vm}/network/pcap?run={run}")
    assert retained.startswith(first_pcap), "capture re-enable replaced existing pcap records"
    assert parse_pcap(retained) >= parse_pcap(first_pcap)
    stopped = update({"network": False, "level": "metadata"})
    assert stopped["allowed_bytes"] >= first_totals["allowed_bytes"], (first_totals, stopped)
    assert stopped["pcap_bytes"] >= len(first_pcap)
    markers = [detail(event, "kind") for event in events(harness, vm, kind="marker", limit=1000)]
    assert "monitoring-enabled" in markers and "monitoring-level-changed" in markers and "monitoring-disabled" in markers, markers
    assert "boot" not in markers and "stop" not in markers, markers
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    current = harness.request("GET", f"/v1/vms/{vm}")
    current["spec"]["monitoring"] = METADATA
    harness.request("PUT", f"/v1/vms/{vm}", current["spec"])
    assert not summary(harness, vm, run)["enabled"], "completed run followed the edited VM default"
    harness.request("POST", f"/v1/vms/{vm}/actions", {"action": "start", "overrides": {"monitoring": pcap}})
    harness.state(vm, "running")
    overridden_run = harness.runs(vm)[0]["id"]
    assert summary(harness, vm)["level"] == "pcap"
    harness.request("PATCH", f"/v1/vms/{vm}/monitoring", METADATA)
    assert summary(harness, vm)["level"] == "metadata", "explicit command retained the active run override"
    assert harness.runs(vm)[0]["id"] == overridden_run
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    assert not summary(harness, vm, run)["enabled"]
    print("PASS network monitoring: live enable, level changes, disable, pcap/history retained, completed Job setting stable", flush=True)
    return vm
