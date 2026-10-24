"""Real guest service publication, isolation, TLS and run-lifecycle acceptance."""
import contextlib
import http.server as httpserver
import json
import secrets
import socket
import subprocess
import threading

from .harness import wait_for
from .service_maps_clients import echo, ensure_closed, http, is_unavailable, udp, websocket, websocket_echo, websocket_session
from .service_maps_fixture import certificates, guest_disk, guest_files
from .service_maps_crash import crash_isolation
from .service_maps_evidence import server as failure_evidence
from .service_maps_model import definition, kernel_evidence, route, tls_backend


class HostEndpoint(httpserver.BaseHTTPRequestHandler):
    hits = 0

    def do_GET(self):
        type(self).hits += 1
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"live-host-endpoint")

    def log_message(self, *_):
        pass


def service_maps(harness):
    cert = certificates(harness)
    disk = guest_disk(harness)
    suffix = secrets.randbelow(10) + 10
    gateway, first, second = f"198.19.{suffix}.1", f"198.19.{suffix}.2", f"198.19.{suffix}.3"
    network = "service-acceptance"
    harness.request("POST", "/v1/networks", {"name": network, "subnet": f"198.19.{suffix}.0/24", "gateway": gateway, "policy": {"mode": "isolated"}})
    harness.networks.append(network)
    for name, path in (("service-cert", cert["cert"]), ("service-key", cert["key"]), ("service-ca", cert["ca"])):
        harness.request("PUT", f"/v1/secrets/{name}", {"value": path.read_text()})
    host = httpserver.ThreadingHTTPServer(("0.0.0.0", 0), HostEndpoint)
    thread = threading.Thread(target=host.serve_forever, daemon=True)
    thread.start()
    maps, vms, http_results = [], [], {}
    try:
        for index, (address, peer) in enumerate(((first, second), (second, first), (f"198.19.{suffix}.4", first)), start=1):
            vm = harness.define(f"service-job-{index}", "", kind="job", memory_mib=256,
                                rootfs={"kind": "local", "path": str(disk)},
                                network={"network": network, "address": address, "mac": f"02:fc:00:00:03:{index:02x}"},
                                files=guest_files(cert, gateway, host.server_address[1], peer))
            vms.append(vm)

        def add(value, targets):
            row = harness.request("POST", "/v1/service-maps", {"definition": value, "bindings": [{"route_id": item["id"], "vm_id": vm} for item, vm in zip(value["routes"], targets)]})
            maps.append(row["id"])
            assert row["status"]["state"] not in ("error", "degraded"), row
            return row["definition"]["listener"]["bind"]["port"], row["id"]

        tcp_port, tcp_map = add(definition("service-tcp", "tcp", [route(port=10022)]), [vms[0]])
        # The fixture no longer creates the worker parent; the first worker launch must have.
        enabled = set((harness.service_cgroup / "cgroup.subtree_control").read_text().split())
        assert {"cpu", "memory", "pids"} <= enabled, f"{harness.service_cgroup} lacks controllers: {enabled}"
        udp_port, udp_map = add(definition("service-udp", "udp", [route(port=10053)]), [vms[0]])
        quiet_port, quiet_map = add(definition("service-unmonitored", "tcp", [route(port=10022)], monitoring="off"), [vms[0]])
        probe_port, _ = add(definition("service-probe-source", "tcp", [route(port=10024)]), [vms[0]])
        hosts = [route("app", ["app.example.test"], websocket=True), route("other", ["other.example.test"], websocket=True)]
        http_port, http_map = add(definition("service-http", "http", hosts), vms)
        secure_hosts = [route("app", ["app.example.test"], websocket=True), route("other", ["other.example.test"], websocket=True)]
        https_port, _ = add(definition("service-https", "http", secure_hosts, tls=True), vms)
        passthrough, _ = add(definition("service-passthrough", "tls-passthrough", [route(hostnames=["app.example.test"], port=10443)]), [vms[0]])
        terminated, _ = add(definition("service-terminated", "tls-stream", [route(hostnames=["app.example.test"], port=10443, backend=tls_backend({"mode": "ca", "certificate": {"secret": "service-ca"}}))], tls=True), [vms[0]])
        assert http(http_port)[0] == 503, "stopped job received forwarding or wrong unavailable status"
        assert all(harness.request("GET", f"/v1/vms/{vm}")["state"] != "running" for vm in vms), "service publication auto-started a job"
        for vm in vms:
            harness.action(vm, "start")
            wait_for("service guest ready", lambda vm=vm: "FIREMAGE_SERVICES_READY" in harness.console(vm))
        with socket.socket() as probe:
            probe.settimeout(2)
            assert probe.connect_ex((f"198.19.{suffix}.4", 10080)) != 0, "unattached isolated VM accepts host traffic"
        assert harness.request("GET", f"/v1/vms/{vms[2]}")["spec"].get("services", []) == []
        _live_attachments(harness, add, vms[2])
        first_run = harness.runs(vms[0])[0]["id"]
        token = wait_for("HTTP service ready", lambda: _token(http_port, http_results))
        other = http(http_port, hostname="other.example.test")[1]
        assert token != other, "shared listener routed both hostnames to the same VM"
        assert http(http_port, hostname="unknown.example.test")[0] == 404
        assert http(https_port, ca=cert["ca"])[1] == token
        assert http(https_port, hostname="other.example.test", ca=cert["ca"])[1] == other
        assert http(passthrough, ca=cert["ca"])[1] == token
        assert http(terminated, ca=cert["ca"])[1] == token
        websocket(http_port)
        websocket(https_port, ca=cert["ca"])
        live = echo(tcp_port)
        with echo(quiet_port):
            pass
        for payload in (b"udp-service\x00\xff", b"", bytes(range(256)), bytes(range(256)) * 64, bytes(range(256)) * 255 + bytes(range(227))):
            udp(udp_port, payload)
        assert harness.request("GET", f"/v1/service-maps/{quiet_map}/events")["events"] == [], "off service recorded metadata"
        _fragment_denial(gateway, http_port, udp_port)
        _trust_cases(harness, add, vms[0], cert, token)
        assert http(host.server_address[1])[0] == 200, "host denial endpoint is not listening"
        hits = HostEndpoint.hits
        with echo(probe_port):
            status, denial_body = http(http_port, path="/probe")
        assert status == 200 and json.loads(denial_body) == {"host": True, "lateral": True}, denial_body
        assert HostEndpoint.hits == hits, "mapped guest source port reached an unrelated host service"
        kernel_evidence(harness)
        sibling = websocket_session(http_port, hostname="other.example.test")
        live.sendall(b"still-live")
        assert live.recv(10) == b"still-live", "retained TCP stream expired before stop"
        harness.action(vms[0], "stop")
        ensure_closed(live)
        websocket_echo(sibling, b"sibling-survived-stop")
        assert http(http_port)[0] == 503 and http(http_port, hostname="other.example.test")[1] == other
        old = wait_for("stopped service events finalized", lambda: _closed_events(harness, vms[0], first_run))
        harness.action(vms[0], "start")
        second_run = wait_for("new service run identity", lambda: _new_run(harness, vms[0], first_run))
        wait_for("restarted service guest", lambda: "FIREMAGE_SERVICES_READY" in harness.console(vms[0], run=second_run))
        newer = wait_for("restarted HTTP route", lambda: _token(http_port, http_results))
        assert second_run != first_run and newer != token
        websocket_echo(sibling, b"sibling-survived-start")
        sibling.close()
        active = echo(tcp_port, b"recovery-stream")
        harness.stop_server()
        ensure_closed(active)
        harness.start_server()
        assert wait_for("recovered service route", lambda: _token(http_port, http_results)) == newer
        assert harness.runs(vms[0])[0]["id"] == second_run, "recovery started another job run"
        crash_isolation(harness, vms[0], gateway, http_port, udp_port, second_run, newer)
        wait_for("service monitoring persisted", lambda: harness.request("GET", f"/v1/service-maps/{http_map}/events")["events"])
        evidence = {"old_run": first_run, "new_run": second_run, "old_events": old,
                    "events": harness.request("GET", f"/v1/service-maps/{http_map}/events")["events"]}
        assert "BEGIN PRIVATE KEY" not in json.dumps(evidence)
        (harness.results / "service-maps-server.json").write_text(json.dumps(evidence, indent=2))
        print("PASS services: TCP, UDP incl empty datagrams, shared HTTP/HTTPS, SNI, TLS trust, WebSockets, host/lateral denial, stop/restart/recovery and scoped opt-in metadata", flush=True)
    except BaseException as error:
        with contextlib.suppress(Exception):
            failure_evidence(harness, maps, vms, http_results, error)
        raise
    finally:
        for vm in vms:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
        for identifier in maps:
            with contextlib.suppress(Exception):
                current = harness.request("GET", f"/v1/service-maps/{identifier}")
                current["definition"]["enabled"] = False
                updated = harness.request("PUT", f"/v1/service-maps/{identifier}", {"revision": current["revision"], "definition": current["definition"], "bindings": []})
                harness.request("DELETE", f"/v1/service-maps/{identifier}?revision={updated['revision']}")
        host.shutdown()
        host.server_close()
        thread.join(timeout=5)


def _live_attachments(harness, add, vm):
    """The managed NIC alone is sufficient to attach services after guest boot."""
    tcp_port, tcp_map = add(definition("service-live-tcp", "tcp", [route(port=10022)]), [])
    udp_port, udp_map = add(definition("service-live-udp", "udp", [route(port=10053)]), [])
    http_port, http_map = add(definition("service-live-http", "http", [route("live", ["app.example.test"], websocket=True)]), [])
    bindings = []
    for identifier in (tcp_map, udp_map, http_map):
        row = harness.request("GET", f"/v1/service-maps/{identifier}")
        bindings.append({"service_map_id": identifier, "route_id": row["definition"]["routes"][0]["id"]})
    harness.request("PUT", f"/v1/vms/{vm}/services", {"services": bindings, "expected": []})
    stream = echo(tcp_port)
    upgraded = websocket_session(http_port)
    udp(udp_port, b"first-post-boot-attachment")
    # A catalog binding save preserves unchanged TCP and WebSocket targets.
    current = harness.request("GET", f"/v1/service-maps/{http_map}")
    harness.request("PUT", f"/v1/service-maps/{http_map}", {"revision": current["revision"],
        "definition": current["definition"], "bindings": [{"route_id": bindings[2]["route_id"], "vm_id": vm}]})
    websocket_echo(upgraded, b"unchanged-target-survived")
    assert http(http_port)[0] == 200, "unchanged save rejected new connections"
    stream.sendall(b"retained")
    assert stream.recv(8) == b"retained"
    # Removing the final attachment revokes established leases without stopping the VM.
    harness.request("PUT", f"/v1/vms/{vm}/services", {"services": [], "expected": bindings})
    ensure_closed(stream)
    ensure_closed(upgraded)
    assert is_unavailable(http_port), "removed HTTP route still forwards"
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.settimeout(1)
        probe.sendto(b"revoked", ("127.0.0.1", udp_port))
        try:
            probe.recv(4096)
            raise AssertionError("removed UDP route still forwards")
        except (TimeoutError, ConnectionRefusedError):
            pass
    assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"


def _token(port, probes):
    try:
        status, payload = http(port)
        probes[str(port)] = {"status": status, "body": payload[:4096].decode(errors="replace")}
        return payload if status == 200 else None
    except OSError as error:
        probes[str(port)] = {"error": str(error)}
        return None


def _trust_cases(harness, add, vm, cert, token):
    for name, trust, allowed in [
        ("ca", {"mode": "ca", "certificate": {"secret": "service-ca"}}, True),
        ("certificate", {"mode": "certificate-pin", "sha256": cert["pin"]}, True),
        ("key", {"mode": "public-key-pin", "sha256": cert["spki"]}, True),
        ("insecure", {"mode": "insecure"}, True),
        ("public", {"mode": "system"}, False),
        ("wrong-pin", {"mode": "certificate-pin", "sha256": "0" * 64}, False),
    ]:
        port, identifier = add(definition("service-trust-" + name, "tcp", [route(port=10443, backend=tls_backend(trust))]), [vm])
        if allowed:
            assert http(port)[1] == token, name
        else:
            assert is_unavailable(port), f"{name} guest TLS verification bypassed"
        if name == "ca":
            _reload_ca(harness, identifier, port, cert, token)


def _reload_ca(harness, identifier, port, cert, token):
    alternate = harness.directory / "untrusted-service-ca.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-days", "1", "-subj", "/CN=Untrusted test CA",
                    "-addext", "basicConstraints=critical,CA:TRUE",
                    "-keyout", str(alternate.with_suffix(".key")), "-out", str(alternate)],
                   check=True, capture_output=True, timeout=30)
    for path, allowed in ((alternate, False), (cert["ca"], True)):
        harness.request("PUT", "/v1/secrets/service-ca", {"value": path.read_text()})
        current = harness.request("GET", f"/v1/service-maps/{identifier}")
        harness.request("PUT", f"/v1/service-maps/{identifier}", {
            "revision": current["revision"], "definition": current["definition"]})
        if allowed:
            assert http(port)[1] == token, "restored backend CA was not reloaded"
        else:
            assert is_unavailable(port), "saved service still trusts replaced backend CA"


def _closed_events(harness, vm, run):
    rows = harness.request("GET", f"/v1/vms/{vm}/services/events?run={run}")["events"]
    assert all(row["run_id"] == run for row in rows), rows
    return rows if rows and all(row["state"] != "open" for row in rows) else None


def _new_run(harness, vm, previous):
    rows = harness.runs(vm)
    return rows[0]["id"] if rows and rows[0]["id"] != previous else None


def _fragment_denial(gateway, http_port, udp_port):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as receiver:
        receiver.bind((gateway, 0))
        receiver.settimeout(2)
        udp(udp_port, b"keep-legitimate-association-active")
        status, evidence = http(http_port, path=f"/udp-wrong-port/{receiver.getsockname()[1]}")
        assert status == 200 and json.loads(evidence)["sent"] == 3, evidence
        try:
            data, peer = receiver.recvfrom(65535)
        except TimeoutError:
            return
        raise AssertionError(f"mapped UDP guest reached an ungranted host port: {len(data)} bytes from {peer}")
