"""Foreground direct service publication against a real jailed guest."""
import contextlib
import json
import subprocess

from .harness import wait_for
from .service_maps_clients import echo, ensure_closed, http, udp, websocket
from .service_maps_evidence import direct_live, direct_catalog
from .service_maps_fixture import certificates, guest_disk, guest_files
from .service_maps_model import definition, kernel_evidence, route, tls_backend, toml


def direct_services(harness, run):
    cert = certificates(harness)
    disk = guest_disk(harness)
    run(harness, ["network", "create", "--name", "direct-services", "--subnet", "198.19.209.0/24",
                  "--gateway", "198.19.209.1", "--policy", "isolated"])
    for name, key in (("service-cert", "cert"), ("service-key", "key"), ("service-ca", "ca")):
        run(harness, ["secret", "set", name, "--stdin"], input=cert[key].read_text())
    maps = [definition("direct-service-tcp", "tcp", [route(port=10022)]),
            definition("direct-service-udp", "udp", [route(port=10053)]),
            definition("direct-service-http", "http", [route(hostnames=["app.example.test"], websocket=True)]),
            definition("direct-service-https", "http", [route(hostnames=["app.example.test"], port=10443,
                backend=tls_backend({"mode": "ca", "certificate": {"secret": "service-ca"}}), websocket=True)], tls=True),
            definition("direct-service-quiet", "tcp", [route(port=10022)], monitoring="off")]
    for item in maps:
        path = harness.directory / (item["alias"] + ".toml")
        path.write_text(toml(item))
        run(harness, ["service-map", "create", "--file", path])
    vm_doc = {"name": "direct-services", "kind": "job", "security": {"mode": "jailed"},
              "memory_mib": 256, "rootfs": {"kind": "local", "path": str(disk)},
              "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init",
              "network": {"network": "direct-services", "address": "198.19.209.2", "mac": "02:fc:00:00:03:20"},
              "files": guest_files(cert, "198.19.209.1", 9, "198.19.209.3")}
    config = harness.directory / "direct-services-vm.toml"
    config.write_text('version=1\nkernel_alias="linux"\n[vm]\n' + toml(vm_doc))
    vm = json.loads(run(harness, ["vm", "import", "--file", config]).stdout)["id"]
    for item in maps:
        run(harness, ["vm", "service", "attach", vm, item["alias"], "app"])
    ports = [item["listener"]["bind"]["port"] for item in maps]
    tokens, runs = [], []
    for attempt in range(2):
        log = harness.results / f"direct-services-{attempt}.log"
        probes, failure = {}, None
        with log.open("w+") as output:
            process = subprocess.Popen([str(harness.binary), "direct", "-d", str(harness.direct_dir),
                                        "vm", "start", vm], env=harness.env, stdout=output, stderr=output)
            try:
                token = wait_for("direct guest service listener", lambda: _ready(ports[2], process, log, probes))
                tokens.append(token)
                connection = echo(ports[0])
                udp(ports[1], b"direct-datagram")
                udp(ports[1], b"")
                udp(ports[1], bytes(range(256)) * 64)
                udp(ports[1], bytes(range(256)) * 255 + bytes(range(227)))
                assert http(ports[3], ca=cert["ca"])[1] == token
                websocket(ports[2])
                websocket(ports[3], ca=cert["ca"])
                echo(ports[4]).close()
                kernel_evidence(harness)
                assert http(ports[2], path="/finish")[0] == 200
                assert process.wait(timeout=60) == 0, log.read_text()
                ensure_closed(connection)
            except BaseException as error:
                with contextlib.suppress(Exception):
                    failure = direct_live(harness, vm, process, log, probes, error)
                raise
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=20)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=10)
                if failure is not None:
                    with contextlib.suppress(Exception):
                        direct_catalog(harness, maps, vm, failure)
        rows = json.loads(run(harness, ["vm", "run", "list", vm]).stdout)["runs"]
        runs.append(rows[0]["id"])
        events = json.loads(run(harness, ["vm", "service", "events", vm, "--run", runs[-1]]).stdout)["events"]
        assert events and all(row["run_id"] == runs[-1] and row["state"] != "open" for row in events), events
        assert any(row["protocol"] == "websocket" and row["bytes_in"] > 0 and row["bytes_out"] > 0 for row in events), events
        quiet = json.loads(run(harness, ["service-map", "events", maps[-1]["alias"]]).stdout)
        assert quiet["events"] == [], quiet
        (harness.results / f"direct-service-events-{attempt}.json").write_text(json.dumps(events, indent=2))
    assert tokens[0] != tokens[1] and runs[0] != runs[1], "direct service reused an old job generation"
    print("PASS direct services: TCP, UDP including empty packets, HTTP/HTTPS, WebSocket, backend CA, isolation and latest runs", flush=True)


def _ready(port, process, log, probes):
    assert process.poll() is None, log.read_text()
    try:
        status, body = http(port)
        probes[str(port)] = {"status": status, "body": body[:4096].decode(errors="replace")}
        return body if status == 200 else None
    except OSError as error:
        probes[str(port)] = {"error": str(error)}
        return None
