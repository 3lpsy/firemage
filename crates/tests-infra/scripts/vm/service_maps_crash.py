"""Service isolation across trusted-daemon SIGKILL and subsequent recovery."""
import errno
import json
import socket
import time

from .harness import wait_for
from .service_maps_clients import http, udp


def crash_isolation(harness, vm, gateway, http_port, udp_port, run, token):
    receiver = None
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.settimeout(5)
        client.connect(("127.0.0.1", udp_port))
        client.send(b"crash-association")
        assert client.recv(100) == b"crash-association"
        status, raw = http(http_port, path="/udp-arm")
        assert status == 200, raw
        armed = json.loads(raw)
        address, port = armed["peer"]
        assert address == gateway and 1024 <= port <= 65535, armed
        harness.server.kill()
        harness.server.wait(timeout=10)
        harness.server = None
        began = time.monotonic()
        bound_at = None
        try:
            # Cover the old grant's complete 30-second lifetime, not just immediate reuse.
            deadline = began + 35
            while time.monotonic() < deadline:
                if receiver is None:
                    candidate = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                    try:
                        candidate.bind((address, port))
                    except OSError as error:
                        candidate.close()
                        assert error.errno == errno.EADDRINUSE, error
                        time.sleep(0.1)
                        continue
                    receiver = candidate
                    receiver.settimeout(0.2)
                    bound_at = time.monotonic() - began
                try:
                    payload, sender = receiver.recvfrom(65535)
                    raise AssertionError(f"guest reached unrelated host receiver after daemon crash: {sender}, {payload!r}")
                except TimeoutError:
                    pass
            assert bound_at is not None, "UDP port was never reused; stale-socket isolation was not exercised"
            harness.start_server()
            assert wait_for("HTTP recovered after SIGKILL", lambda: _ready(http_port)) == token
            assert harness.runs(vm)[0]["id"] == run, "crash recovery restarted the job"
            status, raw = http(http_port, path="/udp-probe-status")
            result = json.loads(raw)
            assert status == 200 and result["sent"] >= 20 and result["error"] is None, result
            assert result["peer"] == armed["peer"], result
            udp(udp_port, b"after-daemon-crash")
            udp(udp_port, b"")
            (harness.results / "service-udp-crash-isolation.json").write_text(json.dumps({
                "old_gateway_port": port, "receiver_bound_after_seconds": bound_at,
                "observation_seconds": 35, "guest_datagrams_sent": result["sent"],
                "run_id": run, "unrelated_receiver_datagrams": 0,
            }, indent=2))
            print("PASS service daemon SIGKILL: old UDP source cannot reach unrelated host socket; same job recovers HTTP and UDP", flush=True)
        finally:
            if receiver is not None:
                receiver.close()
            if harness.server is None:
                harness.start_server()


def _ready(port):
    try:
        status, body = http(port)
        return body if status == 200 else None
    except OSError:
        return None
