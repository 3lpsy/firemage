"""Real guest Unix egress, credential drop, live binding and revoked-grant repair."""
import contextlib
import json
import os
from pathlib import Path
import socket
import socketserver
import struct
import subprocess
import tempfile
import threading

from .harness import wait_for
from .security import socket_process


class HostSocket(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True

    def __init__(self, path):
        self.connections = []
        self.lock = threading.Lock()
        super().__init__(str(path), Echo)
        os.chmod(path, 0o666)

    def count(self):
        with self.lock:
            return len(self.connections)


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(5)
        peer = struct.unpack("3i", self.request.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        groups = self.request.getsockopt(socket.SOL_SOCKET, getattr(socket, "SO_PEERGROUPS", 59), 256)
        assert peer[1:] == (65534, 65534) and groups == b"", (peer, groups)
        received = b""
        while not received.endswith(b"\n") and len(received) < 128:
            packet = self.request.recv(128)
            if not packet:
                return
            received += packet
        assert received == b"unix-request\n", received
        self.request.sendall(b"unix-reply\n")
        with self.server.lock:
            self.server.connections.append(peer)


def unix_egress(harness, fixture):
    previous = {key: harness.env.get(key) for key in (
        "FIREMAGE_UNIX_TUNNEL_GRANTS",)}
    vm, policies = None, []
    with tempfile.TemporaryDirectory(prefix="firemage-unix-", dir="/run") as directory:
        os.chmod(directory, 0o755)
        path = Path(directory) / "host.socket"
        with HostSocket(path) as service:
            thread = threading.Thread(target=service.serve_forever, daemon=True)
            thread.start()
            try:
                owner = harness.request("GET", "/v1/me")["id"]
                grants = [{"name": name, "path": str(path), "owners": [owner],
                           "uid": 65534, "gid": 65534, "peer_uid": 0}
                          for name in ("unix-first", "unix-second")]
                harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = json.dumps(grants)
                restart(harness)
                for name in ("unix-first", "unix-second"):
                    policies.append(harness.request("POST", "/v1/egress/policies", {
                        "alias": name, "policy": {"tunnels": [{"name": "device", "listen_port": 27015,
                                                                "target_unix": name}]}})["id"])
                attachment = harness.request("GET", f"/v1/networks/{fixture.network}/suggestion")
                vm = harness.define("unix-live-egress", guest_script(fixture.gateway), network=attachment,
                                    monitoring={"network": True, "level": "metadata"})
                harness.action(vm, "start")
                wait_for("Unix guest boot", lambda: "FIREMAGE_UNIX_STARTED" in harness.console(vm))
                api_socket = harness.data / "jailer" / "firecracker" / vm / "root" / "api.sock"
                pid = socket_process(api_socket)
                started = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]
                assign(harness, vm, policies[0])
                wait_for("live Unix attachment", lambda: service.count() > 0)
                wait_for("Unix guest reply", lambda: "FIREMAGE_UNIX_CONNECTED" in harness.console(vm))
                pending = harness.data / "egress-pending" / vm
                pending.parent.mkdir(mode=0o700, exist_ok=True)
                pending.write_text("")
                os.chmod(pending, 0o600)
                tap = "fm" + vm.replace("-", "")[:10]
                subprocess.run(["ip", "link", "set", tap, "down"], check=True, timeout=10)
                before = service.count()
                assign(harness, vm, policies[0])
                assert not pending.exists(), "same-binding retry left a stale recovery marker"
                wait_for("same-binding guest recovery", lambda: service.count() > before)
                harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = json.dumps(grants[1:])
                restart(harness)
                status = harness.request("GET", f"/v1/vms/{vm}/egress")
                assert not status["active"] and status["tunnels"][0]["socket_status"] == "unavailable", status
                assert pending.exists(), "revoked grant did not preserve fail-closed recovery"
                assign(harness, vm, None)
                assert not pending.exists(), "unbinding left a stale recovery marker"
                before = service.count()
                assign(harness, vm, policies[1])
                wait_for("replacement guest recovery", lambda: service.count() > before)
                current = harness.request("GET", f"/v1/vms/{vm}")
                assert current["state"] == "running" and socket_process(api_socket) == pid, current
                assert Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19] == started
                status = harness.request("GET", f"/v1/vms/{vm}/egress")
                assert status["active"] and status["tunnels"][0]["target_unix"] == "unix-second", status
                print("PASS Unix egress: root credential/group drop, live post-boot binding, direct routing, same-binding retry, revoked-grant status, live unbind/replacement without VM restart", flush=True)
            finally:
                if vm:
                    with contextlib.suppress(Exception):
                        (harness.results / "unix-egress-console.log").write_text(harness.console(vm))
                        (harness.results / "unix-egress-status.log").write_text(json.dumps({
                            "status": harness.request("GET", f"/v1/vms/{vm}/egress"),
                            "events": harness.request("GET", f"/v1/vms/{vm}/network?limit=100"),
                        }, indent=2))
                    with contextlib.suppress(Exception):
                        harness.action(vm, "stop")
                        harness.request("DELETE", f"/v1/vms/{vm}")
                for policy in policies:
                    with contextlib.suppress(Exception):
                        harness.request("DELETE", f"/v1/egress/policies/{policy}")
                for key, value in previous.items():
                    if value is None:
                        harness.env.pop(key, None)
                    else:
                        harness.env[key] = value
                restart(harness)
                service.shutdown()
                thread.join(timeout=5)


def restart(harness):
    harness.stop_server()
    harness.start_server()


def assign(harness, vm, policy):
    return harness.request("PUT", f"/v1/vms/{vm}/egress-policy", {"policy_id": policy})


def guest_script(gateway):
    return f"""set -eu
echo FIREMAGE_UNIX_STARTED
for attempt in $(seq 1 240); do
    (printf 'unix-request\\n' | timeout 2 nc {gateway} 27015 || true) > /firemage/output/unix
    if grep -qx unix-reply /firemage/output/unix; then echo FIREMAGE_UNIX_CONNECTED; fi
    sleep 0.2
done
"""
