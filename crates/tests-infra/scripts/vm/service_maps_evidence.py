"""Bounded service diagnostics captured before fixture cleanup removes runtime state."""
import json
import ipaddress
import os
import selectors
import subprocess
import time
import urllib.request
import uuid

LIMIT = 64 * 1024


def _attempt(operation):
    try:
        return operation()
    except Exception as error:
        return {"error": str(error)[:4096]}


def _command(command, env=None):
    process = subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    deadline, output, sizes = time.monotonic() + 3, {"stdout": b"", "stderr": b""}, {}
    try:
        with selectors.DefaultSelector() as readable:
            for name, stream in (("stdout", process.stdout), ("stderr", process.stderr)):
                os.set_blocking(stream.fileno(), False)
                readable.register(stream, selectors.EVENT_READ, name)
            while readable.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise subprocess.TimeoutExpired(command, 3)
                for key, _ in readable.select(remaining):
                    data = os.read(key.fileobj.fileno(), 8192)
                    if not data:
                        readable.unregister(key.fileobj)
                        continue
                    name = key.data
                    sizes[name] = sizes.get(name, 0) + len(data)
                    output[name] = (output[name] + data)[-(LIMIT if name == "stdout" else 4096):]
        process.wait(timeout=max(0, deadline - time.monotonic()))
        return {"exit_code": process.returncode,
                **{name: data.decode(errors="replace") for name, data in output.items()},
                "truncated": {name: sizes.get(name, 0) > len(data) for name, data in output.items()}}
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=3)
        process.stdout.close()
        process.stderr.close()


def _uuid(value):
    assert isinstance(value, str) and str(uuid.UUID(value)) == value, "invalid fixture identifier"
    return value


def _device(vm):
    return "fm" + _uuid(vm).replace("-", "")[:10]


def _firewall(vms):
    tables = {}
    for vm in vms:
        table = _device(vm)
        for family, name in (("netdev", table), ("inet", table + "services")):
            tables[f"{family}/{name}"] = _attempt(
                lambda family=family, name=name: _command(["nft", "-a", "list", "table", family, name]))
    return tables


def _api(harness, path):
    request = urllib.request.Request(harness.base + path,
        headers={"Authorization": "Bearer " + harness.token})
    with harness.opener.open(request, timeout=3) as response:
        data = response.read(2 * 1024 * 1024 + 1)
        assert len(data) <= 2 * 1024 * 1024, "oversized fixture diagnostic response"
        return json.loads(data)


def _vm(harness, vm):
    _uuid(vm)
    row = _api(harness, f"/v1/vms/{vm}")
    return {"id": row["id"], "state": row["state"], "error": row.get("error"),
            "network": row["spec"].get("network"), "services": row["spec"].get("services", []),
            "kernel": _attempt(lambda: _network(harness, vm, row["spec"].get("network"))),
            "serial": _attempt(lambda: _serial(harness, vm))}


def _network(harness, vm, attachment):
    device = _device(vm)
    commands = {"link": ["ip", "-j", "link", "show", "dev", device],
                "addresses": ["ip", "-j", "address", "show", "dev", device],
                "neighbors": ["ip", "-j", "neigh", "show", "dev", device]}
    if attachment:
        for key in ("address", "address6"):
            if not attachment.get(key):
                continue
            address = ipaddress.ip_address(attachment[key])
            family = "-6" if address.version == 6 else "-4"
            commands[f"route{address.version}"] = ["ip", "-j", "-N", family, "route", "get", str(address)]
            prefix = f"{address}/{address.max_prefixlen}"
            commands[f"sockets{address.version}"] = ["ss", family, "-nto", "dst", prefix]
    evidence = {key: _attempt(lambda command=command: _command(command)) for key, command in commands.items()}
    if attachment:
        for key in ("address", "address6"):
            if attachment.get(key):
                evidence["bound_" + key] = _attempt(lambda key=key: _bound_route(harness, attachment, key))
    return evidence


def _bound_route(harness, attachment, key):
    network = _uuid(attachment["network"])
    definition = _api(harness, f"/v1/networks/{network}")
    address = ipaddress.ip_address(attachment[key])
    gateway = ipaddress.ip_address(definition["gateway6" if address.version == 6 else "gateway"])
    assert gateway.version == address.version, "fixture gateway family differs"
    return _command(["ip", "-j", "-N", "-6" if address.version == 6 else "-4",
                     "route", "get", str(address), "from", str(gateway)])


def _serial(harness, vm):
    _uuid(vm)
    runs = _api(harness, f"/v1/vms/{vm}/runs")["runs"]
    if not runs:
        return {"run": None, "tail": ""}
    run = _uuid(runs[0]["id"])
    vm_directory = harness.data / "vms" / vm
    run_directory = vm_directory / "runs" / run
    for directory in (harness.data, harness.data / "vms", vm_directory, vm_directory / "runs", run_directory):
        assert directory.is_dir() and not directory.is_symlink(), "unsafe fixture serial directory"
    path = run_directory / "serial.log"
    assert path.is_file() and not path.is_symlink(), "unsafe fixture serial file"
    return {"run": run, "tail": _tail(path)}


def _save(harness, name, evidence):
    try:
        path = harness.results / name
        path.write_text(json.dumps(evidence, indent=2))
        print(f"Services failure evidence saved to {path}: {len(evidence)} fields", flush=True)
    except Exception as error:
        print(f"Unable to preserve Services failure evidence: {error}", flush=True)


def server(harness, maps, vms, probes, error):
    evidence = {"error": str(error)[:4096], "http": probes, "maps": {}, "vms": {},
                "firewall": _attempt(lambda: _firewall(vms))}
    for vm in vms:
        evidence["vms"][vm] = _attempt(lambda vm=vm: _vm(harness, vm))
    for identifier in maps:
        evidence["maps"][identifier] = {
            "status": _attempt(lambda identifier=identifier: _api(harness, f"/v1/service-maps/{identifier}/status")),
            "events": _attempt(lambda identifier=identifier: _api(harness, f"/v1/service-maps/{identifier}/events?limit=50")),
        }
    _save(harness, "services-failure.json", evidence)


def direct_live(harness, vm, process, log, probes, error):
    evidence = {"error": str(error)[:4096], "vm": vm, "http": probes,
                "process": {"pid": process.pid, "exit_code": process.poll()},
                "firewall": _attempt(lambda: _firewall([vm])),
                "log": _attempt(lambda: _tail(log)),
                "catalog_phase": "after foreground exit; exclusive directory lock prevents live CLI reads"}
    _save(harness, "direct-services-failure.json", evidence)
    return evidence


def _tail(path):
    with path.open("rb") as source:
        source.seek(0, 2)
        source.seek(max(0, source.tell() - LIMIT))
        return source.read(LIMIT).decode(errors="replace")


def direct_catalog(harness, maps, vm, evidence):
    base = [str(harness.binary), "direct", "-d", str(harness.direct_dir)]
    evidence["maps"] = {}
    for item in maps:
        alias = item["alias"]
        evidence["maps"][alias] = {
            action: _attempt(lambda action=action: _command(
                base + ["service-map", action, alias] + (["--limit", "50"] if action == "events" else []), harness.env))
            for action in ("get", "status", "events")
        }
    evidence["vm_runs"] = _attempt(lambda: _command(base + ["vm", "run", "list", vm], harness.env))
    _save(harness, "direct-services-failure.json", evidence)
