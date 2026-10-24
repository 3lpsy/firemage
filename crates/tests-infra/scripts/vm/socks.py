"""Real VM SOCKS TCP/UDP routing, source isolation and live policy revocation."""
import contextlib
import json
import os
from pathlib import Path
import re
import secrets
import socket
import socketserver
import subprocess
import threading

from .egress import Echo
from .harness import wait_for
from .service_maps_fixture import guest_disk
from .socks_upstream import upstream
from .socks_lifecycle import lifecycle


class DatagramEcho(socketserver.BaseRequestHandler):
    def handle(self):
        packet, stream = self.request
        stream.sendto(packet, self.client_address)


@contextlib.contextmanager
def origins(target):
    family = socket.AF_INET6 if ":" in target else socket.AF_INET
    class Tcp(socketserver.ThreadingTCPServer):
        address_family = family
        daemon_threads = True
    class Udp(socketserver.ThreadingUDPServer):
        address_family = family
        daemon_threads = True
    tcp = Tcp((target, 0), Echo)
    udp = Udp((target, 0), DatagramEcho)
    while tcp.server_address[1] == udp.server_address[1]:
        udp.server_close()
        udp = Udp((target, 0), DatagramEcho)
    threads = []
    try:
        for server in (tcp, udp):
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            threads.append(thread)
        yield tcp.server_address[1], udp.server_address[1]
    finally:
        for server in (tcp, udp):
            server.shutdown()
            server.server_close()
        for thread in threads:
            thread.join(timeout=5)


def define(harness, name, config, **extra):
    script = ("set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
              "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
              "export PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
              "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
              "/opt/service-python/python3 /firemage/input/socks-probe.py\n")
    return harness.define(name, script, memory_mib=256,
        rootfs={"kind": "local", "path": str(guest_disk(harness))}, mount_init="managed-v1",
        files=[{"path": "run.sh", "content": script},
               {"path": "socks-probe.py", "content": Path(__file__).with_name("socks_guest.py").read_text()},
               {"path": "socks_guest.py", "content": Path(__file__).with_name("socks_guest.py").read_text()},
               {"path": "socks_lifecycle_guest.py", "content": Path(__file__).with_name("socks_lifecycle_guest.py").read_text()},
               {"path": "socks-config.json", "content": json.dumps(config)}], **extra)


def verify(harness, ipv6=False):
    subnet = secrets.randbelow(90) + 20
    prefix = f"fd52:{secrets.randbelow(65535) + 1:x}:{secrets.randbelow(65535) + 1:x}"
    target = f"{prefix}:1::1" if ipv6 else f"198.18.{subnet}.1"
    gateway = f"{prefix}:2::1" if ipv6 else f"198.19.{subnet}.1"
    interface, network = f"fms{os.getpid():x}", f"socks-acceptance-v{6 if ipv6 else 4}"
    definition = {"name": network, "policy": {"mode": "firemage-only"}}
    if ipv6:
        definition.update(subnet6=f"{prefix}:2::/64", gateway6=gateway)
    else:
        definition.update(subnet=f"198.19.{subnet}.0/24", gateway=gateway)
    subprocess.run(["ip", "link", "add", interface, "type", "dummy"], check=True, timeout=10)
    try:
        args = ["ip", "addr", "add", f"{target}/{128 if ipv6 else 32}", "dev", interface]
        if ipv6:
            args.append("nodad")
        subprocess.run(args, check=True, timeout=10)
        subprocess.run(["ip", "link", "set", interface, "up"], check=True, timeout=10)
        harness.request("POST", "/v1/networks", definition)
        harness.networks.append(network)
        with origins(target) as ports, upstream() as proxy:
            exercise(harness, network, target, gateway, ports, proxy)
    finally:
        subprocess.run(["ip", "link", "delete", interface], check=True, timeout=10)


def exercise(harness, network, target, gateway, ports, proxy):
    tcp, udp = ports
    row = harness.request("POST", "/v1/egress/proxies", {"alias": network + "-upstream",
        "proxy": {"url": f"socks5://127.0.0.1:{proxy.server_address[1]}", "udp": {}}})
    harness.stop_server()
    harness.env["FIREMAGE_OUTBOUND_DNS_DELEGATIONS"] = (
        f'owner = "{row["owner_id"]}"\nproxy = "{row["id"]}"\n'
        'hosts = ["*.acceptance.invalid"]\n')
    harness.start_server()
    rules = [{"transport": transport, "destination": {"kind": "network", "cidr": f"{target}/{128 if ':' in target else 32}"},
              "ports": {"first": port, "last": port}, "connection": {"route": {"mode": "direct"}}}
             for transport, port in (("tcp", tcp), ("udp", udp))]
    rules.append({"transport": "udp", "destination": {"kind": "host", "host": "*.acceptance.invalid"},
                  "ports": {"first": udp, "last": udp},
                  "connection": {"route": {"mode": "proxy", "proxy": row["id"]}, "dns": "proxy"}})
    policy = harness.request("POST", "/v1/egress/policies", {
        "alias": network, "policy": {"socks": rules}})
    config = {"target": target, "gateway": gateway, "listener": 1080, "tcp": tcp, "udp": udp}
    attachment = harness.request("GET", f"/v1/networks/{network}/suggestion")
    vm = define(harness, network + "-client", config, network=attachment,
                socks_listener={"port": 1080, "tcp": True, "udp": True}, egress_policies=[policy["id"]])
    try:
        harness.action(vm, "start")
        def ready():
            output = harness.console(vm)
            assert "Traceback" not in output, output
            return re.search(r"FIREMAGE_SOCKS_READY (\S+) (\d+)", output)
        marker = wait_for("SOCKS direct and upstream flows", ready, timeout=210)
        relay = [marker[1], int(marker[2])]
        attacker = define(harness, network + "-other", {**config, "attacker": True, "relay": relay},
                          network=harness.request("GET", f"/v1/networks/{network}/suggestion"))
        harness.action(attacker, "start")
        harness.state(attacker, "stopped", timeout=60)
        assert harness.output(attacker, "exit-code") == b"0\n", harness.console(attacker)
        assert harness.output(attacker, "result") == b"source-isolation-ok\n"
        assert sorted(proxy.names) == ["one.acceptance.invalid", "two.acceptance.invalid"], proxy.names
        policy = harness.request("PUT", f"/v1/egress/policies/{policy['id']}", {
            "alias": policy["alias"], "revision": policy["revision"], "policy": {"socks": []}})
        harness.state(vm, "stopped", timeout=30)
        assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
        assert harness.output(vm, "result") == b"socks-ok\n"
        wait_for("both upstream UDP controls closed", lambda: proxy.opened == proxy.closed == 2, timeout=10)
        print(f"PASS SOCKS IPv{6 if ':' in target else 4}: TCP echo and denial, direct UDP, two proxy DNS children, source-port pin, "
              "other-VM isolation, fragmentation denial, direct bypass denial, policy revocation", flush=True)
        if ':' not in target:
            lifecycle(harness, network, config, policy, rules, row, proxy, define)
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
