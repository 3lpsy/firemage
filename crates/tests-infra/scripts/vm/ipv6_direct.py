"""Representative IPv6-only and dual-stack foreground direct-mode guests."""
import http.client
import json
import subprocess

from .direct import _run
from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import datagram, decoded, echo, guest_files, request
from .logs import preserve as preserve_logs
from .service_maps_model import definition, route, toml


def verify(harness, fixture):
    harness.direct_dir = harness.directory / "ipv6-direct"
    _run(harness, ["--jailer-uid-base", harness.uid_base, "--jailer-uid-count", harness.uid_count,
                   "--jailer-cgroup-parent", harness.cgroup_parent, "--local-asset-roots", harness.directory, "init"])
    _run(harness, ["kernel", "upload", harness.kernel_dir / "kernel", "--alias", "ipv6-linux"])
    _run(harness, ["secret", "set", "ipv6-egress-key", "--stdin"], input="ipv6-fixture-credential")
    try:
        for dual in (False, True):
            _guest(harness, fixture, dual)
    finally:
        preserve_logs(harness.direct_dir, harness.results, direct=True)
        _run(harness, ["dispose", "--yes"])
    assert not harness.direct_dir.exists()
    assert "netdev fm" not in command("nft", "list", "tables").stdout
    print("PASS direct IPv6-only and dual-stack: actual bootstrap, proxy, crossed TCP/UDP services, clean exit", flush=True)


def _guest(harness, fixture, dual):
    name = "direct-ipv6-dual" if dual else "direct-ipv6-only"
    network = {"name": name, "subnet6": fixture.pool6, "gateway6": fixture.gateway6, "policy": {"mode": "firemage-only"}}
    if dual:
        network.update(subnet=fixture.pool4, gateway=fixture.gateway4)
    path = harness.directory / f"{name}-network.toml"
    path.write_text(toml(network))
    _run(harness, ["network", "create", "--file", path])
    suggestion = json.loads(_run(harness, ["network", "suggest", name]).stdout)
    vm = {"name": name, "kind": "job", "security": {"mode": "jailed"}, "memory_mib": 256,
          "rootfs": {"kind": "local", "path": str(fixture.disk)},
          "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init",
          "network": {**suggestion, "network": name}, "files": guest_files(fixture, suggestion), "egress": fixture.policy(),
          "monitoring": {"network": True, "level": "metadata"}}
    path = harness.directory / f"{name}.toml"
    path.write_text('version=1\nkernel_alias="ipv6-linux"\n[vm]\n' + toml(vm))
    identifier = json.loads(_run(harness, ["vm", "import", "--file", path]).stdout)["id"]
    maps = []
    for mode, port in (("tcp", 10080), ("tcp", 10022), ("udp", 10053)):
        entry = route(port=port)
        entry["guest_family"] = "ipv6"
        item = definition(f"{name}-{port}", mode, [entry])
        config = harness.directory / (item["alias"] + ".toml")
        config.write_text(toml(item))
        _run(harness, ["service-map", "create", "--file", config])
        _run(harness, ["vm", "service", "attach", identifier, item["alias"], "app"])
        maps.append(item)
    control = maps[0]["listener"]["bind"]["port"]
    log = harness.results / f"{name}.log"
    with log.open("w+") as output:
        process = subprocess.Popen([str(harness.binary), "direct", "-d", str(harness.direct_dir), "vm", "start", identifier],
                                   env=harness.env, stdout=output, stderr=output)
        try:
            def ready():
                assert process.poll() is None, log.read_text()
                try:
                    return request("127.0.0.1", control, {"kind": "identity"})
                except (OSError, AssertionError, http.client.HTTPException):
                    return None
            current = wait_for("direct IPv6 guest", ready)
            assert current["ok"] and current["network"]["hostname"] == [fixture.gateway4 if dual else fixture.gateway6]
            with echo("127.0.0.1", maps[1]["listener"]["bind"]["port"]):
                pass
            for payload in (b"", bytes(range(256)) * 64):
                datagram("127.0.0.1", maps[2]["listener"]["bind"]["port"], payload).close()
            for host in (fixture.host4, fixture.host6):
                result = request("127.0.0.1", control, {"kind": "proxy", "gateway": fixture.gateway6,
                                                      "host": host, "port": fixture.port})
                assert result.get("status") == 200 and decoded(result) == b"ipv6-origin-ok", (host, result)
            assert request("127.0.0.1", control, {"kind": "finish"})["ok"]
            assert process.wait(timeout=60) == 0, log.read_text()
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=10)
    events = json.loads(_run(harness, ["vm", "network", "events", identifier, "--kind", "http"]).stdout)["events"]
    assert any(row["src"] == suggestion["address6"] for row in events), events
