"""Shared service definitions and kernel/process evidence for server/direct tests."""
import json
from pathlib import Path
import uuid

from .service_maps_fixture import free_port


def route(name="app", hostnames=None, port=10080, backend=None, websocket=False):
    return {"id": str(uuid.uuid4()), "name": name, "hostnames": hostnames or [],
            "guest_port": port, "backend": backend or {"mode": "plain"}, "websocket": websocket}


def definition(name, mode, routes, monitoring="metadata", tls=False):
    listener = {"mode": mode, "bind": {"address": "127.0.0.1", "port": free_port(mode == "udp")}}
    if tls:
        listener["tls"] = {"identities": [{"hostnames": value["hostnames"],
            "certificate": {"secret": "service-cert"}, "private_key": {"secret": "service-key"}}
            for value in routes]}
    value = {"alias": name, "enabled": True, "listener": listener, "routes": routes, "monitoring": monitoring}
    if mode == "udp":
        value["limits"] = {"max_udp_datagram_bytes": 65507}
    return value


def tls_backend(trust):
    return {"mode": "tls", "server_name": "guest.example.test", "trust": trust}


def toml(value):
    def literal(item):
        if isinstance(item, dict):
            return "{" + ",".join(json.dumps(key) + "=" + literal(value) for key, value in item.items()) + "}"
        if isinstance(item, list):
            return "[" + ",".join(map(literal, item)) + "]"
        return json.dumps(item)
    return "\n".join(f"{key}={literal(item)}" for key, item in value.items()) + "\n"


def kernel_evidence(harness):
    rows = []
    for group in harness.service_cgroup.glob("firemage-service-*"):
        pids = (group / "cgroup.procs").read_text().split()
        for pid in pids:
            process = Path("/proc") / pid
            try:
                if (process / "cmdline").read_bytes().split(b"\0")[0] != b"/worker":
                    continue
                status = dict(line.split(":", 1) for line in (process / "status").read_text().splitlines())
                assert int(status["Uid"].split()[0]) == harness.uid_base, status
                assert int(status["CapEff"], 16) == 0 and status["NoNewPrivs"].strip() == "1", status
                for task in (process / "task").iterdir():
                    thread = dict(line.split(":", 1) for line in (task / "status").read_text().splitlines())
                    assert thread["Seccomp"].strip() == "2", thread
                assert not (process / "root/etc/shadow").exists(), "service worker sees host files"
                assert (process / "ns/net").readlink() != Path("/proc/self/ns/net").readlink(), "worker uses host network namespace"
                limits = {key: (group / key).read_text().strip() for key in ("memory.max", "memory.swap.max", "cpu.max", "pids.max")}
                assert limits == {"memory.max": str(256 * 1024 * 1024), "memory.swap.max": "0", "cpu.max": "100000 100000", "pids.max": "16"}, limits
                rows.append({"uid": int(status["Uid"].split()[0]), "limits": limits})
            except FileNotFoundError:
                continue
    assert rows, "no confined service workers found"
    (harness.results / "service-worker-isolation.json").write_text(json.dumps(rows, indent=2))
