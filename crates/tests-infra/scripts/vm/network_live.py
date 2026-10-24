"""Tighten a shared network while two guests keep their TCP connections open."""
import contextlib
import socketserver
import threading
import time

from .harness import wait_for


class Traffic(socketserver.BaseRequestHandler):
    def handle(self):
        peer = self.client_address[0]
        with self.server.guard:
            self.server.connections[peer] = self.server.connections.get(peer, 0) + 1
        self.request.settimeout(1)
        while not self.server.finished.is_set():
            try:
                data = self.request.recv(4096)
            except TimeoutError:
                continue
            if not data:
                return
            with self.server.guard:
                self.server.received[peer] = self.server.received.get(peer, 0) + len(data)


def verify(harness, network, allowed, subnet, gateway):
    with socketserver.ThreadingTCPServer((allowed, 0), Traffic) as server:
        server.daemon_threads = True
        server.guard = threading.Lock()
        server.finished = threading.Event()
        server.received, server.connections = {}, {}
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        vms, addresses = [], [f"{subnet}.3", f"{subnet}.4"]
        try:
            for index, address in enumerate(addresses):
                script = f"""set -eu
ip link set lo up
ip link set eth0 up
ip addr add {address}/24 dev eth0 2>/dev/null || true
ip route add default via {gateway} dev eth0 2>/dev/null || true
while :; do printf 'live-policy-traffic\\n'; sleep 1; done | nc {allowed} {server.server_address[1]}
"""
                vm = harness.define(f"live-policy-{index}", script, network={
                    "network": network, "address": address,
                    "mac": f"02:fc:00:00:01:{index + 3:02x}",
                })
                vms.append(vm)
                harness.action(vm, "start")

            def counts():
                with server.guard:
                    return [server.received.get(address, 0) for address in addresses]

            wait_for("both established TCP connections", lambda: all(counts()))
            rows = harness.request("GET", "/v1/networks")
            row = next(row for row in rows if row["name"] == network)
            spec = {key: value for key, value in row.items() if key != "id"}
            spec["policy"] = {"mode": "isolated"}
            harness.request("PUT", f"/v1/networks/{row['id']}", spec)
            time.sleep(1)
            blocked = counts()
            time.sleep(3)
            assert counts() == blocked, "Tightened policy allowed established TCP traffic"
            spec["policy"] = {"mode": "host-only", "address": allowed}
            harness.request("PUT", f"/v1/networks/{row['id']}", spec)
            wait_for("existing TCP connections after policy restore",
                     lambda: all(current > prior for current, prior in zip(counts(), blocked)), 45)
            with server.guard:
                assert all(server.connections[address] == 1 for address in addresses), server.connections
            assert all(harness.request("GET", f"/v1/vms/{vm}")["state"] == "running" for vm in vms)
            print("PASS live network policy: both established TCP streams blocked and restored without reconnecting", flush=True)
        finally:
            for vm in vms:
                with contextlib.suppress(Exception):
                    harness.action(vm, "stop")
            server.finished.set()
            server.shutdown()
            thread.join(timeout=5)
