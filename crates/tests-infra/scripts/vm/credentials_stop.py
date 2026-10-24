"""Credential authority drains before Stop waits for a held network coordination lock."""
import fcntl
import http.client
import json
import os

from .harness import wait_for
from .policy_routing_cancellation import (
    coordination_path, is_exited, lock_descriptors, process_start,
)
from .security import socket_process


def request(harness, method, path, body):
    connection = http.client.HTTPSConnection(harness.listen, harness.port,
                                           context=harness.context, timeout=90)
    connection.request(method, path, body=json.dumps(body), headers={
        "Content-Type": "application/json", "Authorization": f"Bearer {harness.token}"})
    return connection


def verify(harness, vm, pending_projection=False):
    evidence = {"vm": vm, "pending_projection": pending_projection, "observations": {}}
    connections = []
    pidfd = None
    suffix = "pending-projection" if pending_projection else "active-broker"
    try:
        bindings = harness.request("GET", f"/v1/vms/{vm}/identities")
        assert any(binding["agent_socket"] and binding["status"] == "ready"
                   for binding in bindings["bindings"]), bindings
        socket = harness.data / "jailer/firecracker" / vm / "root/api.sock"
        pid = socket_process(socket)
        start = process_start(pid)
        pidfd = os.pidfd_open(pid)
        assert process_start(pid) == start and not is_exited(pidfd)
        path = coordination_path()
        metadata = path.stat()
        identity = metadata.st_dev, metadata.st_ino
        evidence.update(vmm={"pid": pid, "start": start}, lock_identity=list(identity))

        def observe(stage):
            descriptors = lock_descriptors(harness.server.pid, identity)
            evidence["observations"][stage] = {
                "lock_fds": sorted(descriptors), "vmm_exited": is_exited(pidfd)}
            return descriptors

        wait_for("credential network publications settled", lambda: not observe("before"), timeout=10)
        with path.open("r+") as held:
            current = os.fstat(held.fileno())
            assert (current.st_dev, current.st_ino) == identity
            fcntl.flock(held, fcntl.LOCK_EX)
            assert not observe("held")
            if pending_projection:
                changed = [{key: value for key, value in binding.items() if key in (
                    "identity_id", "alias", "purpose", "enabled", "ssh", "configure_git")}
                    for binding in bindings["bindings"]]
                changed[0]["alias"] += "-updated"
                connections.append(request(harness, "PUT", f"/v1/vms/{vm}/identities", {
                    "revision": bindings["revision"], "bindings": changed}))
                wait_for("credential projection admitted blocked network mutation",
                         lambda: observe("publication"), timeout=30)
                assert not is_exited(pidfd)
            stop = request(harness, "POST", f"/v1/vms/{vm}/actions", {"action": "stop"})
            connections.append(stop)
            wait_for("credential VM exits while network cleanup remains blocked",
                     lambda: bool(observe("stopping")) and is_exited(pidfd), timeout=10)
            evidence["process_exited_before_unlock"] = True
            fcntl.flock(held, fcntl.LOCK_UN)
        response = stop.getresponse()
        body = response.read()
        assert response.status == 200, (response.status, body[:4096])
        assert json.loads(body)["state"] == "stopped", body[:4096]
        wait_for("credential Stop network cleanup settled", lambda: not observe("settled"), timeout=10)
        evidence["cleanup_complete"] = True
    except BaseException as error:
        evidence["error"] = f"{type(error).__name__}: {error}"[:4096]
        raise
    finally:
        for connection in connections:
            connection.close()
        if pidfd is not None:
            os.close(pidfd)
        (harness.results / f"credentials-stop-{suffix}.json").write_text(json.dumps(evidence, indent=2))
    print(f"PASS credential Stop ({suffix}): VMM exited before held network cleanup", flush=True)
