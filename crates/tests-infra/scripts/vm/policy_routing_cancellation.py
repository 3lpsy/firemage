"""A disconnected API caller cannot release an admitted network task's coordination FD."""
import fcntl
import http.client
import json
import os
from pathlib import Path
import select
import time

from .harness import wait_for
from .ipv6_clients import Guest
from .ipv6_snapshot import cleanup
from .policy_routing import rows
from .security import socket_process


def descriptor_identity(pid, descriptor):
    try:
        entry = Path(f"/proc/{pid}/fd/{descriptor}").stat()
        return entry.st_dev, entry.st_ino
    except FileNotFoundError:
        return None


def coordination_path():
    namespace = Path("/proc/self/ns/net").stat()
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    return Path("/run/firemage-network", f"lock.{boot}.{namespace.st_dev}.{namespace.st_ino}")


def lock_descriptors(pid, identity):
    return {entry.name for entry in Path(f"/proc/{pid}/fd").iterdir()
            if descriptor_identity(pid, entry.name) == identity}


def ensure_idle_descriptors(pid, identity):
    descriptors = lock_descriptors(pid, identity)
    assert not descriptors, f"coordination predecessor already admitted: {sorted(descriptors)[:16]}"


def process_start(pid):
    return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]


def is_exited(pidfd):
    return bool(select.select([pidfd], [], [], 0)[0])


def verify(harness, fixture):
    guest = None
    connection, pidfd = None, None
    evidence = {"stage": "define", "observations": {}}
    try:
        guest = Guest(harness, fixture, "routing-cancel-stop", dual=True)
        for identifier in list(guest.maps):
            guest.remove(identifier)
        assert not harness.request("GET", "/v1/service-maps"), "cancellation requires no Service lease writers"
        assert harness.action(guest.vm, "start")["state"] == "running"
        wait_for("cancellation guest serial bootstrap", lambda:
                 "FIREMAGE_IPV6_READY" in harness.console(guest.vm))
        current = harness.action(guest.vm, "refresh")
        assert current["state"] == "running" and not current.get("error"), current
        others = [row["id"] for row in harness.request("GET", "/v1/vms")
                  if row["id"] != guest.vm and row["state"] in ("starting", "running", "paused", "ready", "unknown")]
        assert not others, f"cancellation requires no other live guests: {others}"
        assert not harness.request("GET", "/v1/service-maps"), "cancellation requires no Service lease writers"
        api = harness.data / "jailer/firecracker" / guest.vm / "root/api.sock"
        pid = socket_process(api)
        start = process_start(pid)
        pidfd = os.pidfd_open(pid)
        assert process_start(pid) == start and not is_exited(pidfd), "cancellation VMM identity changed"
        evidence.update(vm=guest.vm, server_pid=harness.server.pid,
                        vmm={"pid": pid, "start": start}, no_service_maps=True,
                        no_other_live_guests=True, stage="drain")
        path = coordination_path()
        metadata = path.stat()
        identity = metadata.st_dev, metadata.st_ino
        evidence["lock_identity"] = list(identity)
        def observe(stage):
            descriptors = lock_descriptors(harness.server.pid, identity)
            evidence["observations"][stage] = {"lock_fds": sorted(descriptors)[:16],
                "descriptor_count": len(descriptors), "vmm_exited": is_exited(pidfd),
                "server_alive": harness.server.poll() is None}
            return descriptors
        wait_for("prior network tasks drained", lambda: not observe("before"), timeout=8)
        with path.open("r+") as held:
            held_metadata = os.fstat(held.fileno())
            assert (held_metadata.st_dev, held_metadata.st_ino) == identity
            fcntl.flock(held, fcntl.LOCK_EX)
            evidence["stage"] = "held"
            observe("held")
            ensure_idle_descriptors(harness.server.pid, identity)
            connection = http.client.HTTPSConnection(harness.listen, harness.port,
                                                     context=harness.context, timeout=10)
            connection.request("POST", f"/v1/vms/{guest.vm}/actions",
                body=json.dumps({"action": "stop"}), headers={"Content-Type": "application/json",
                "Authorization": f"Bearer {harness.token}"})
            evidence.update(stage="admission", request_submitted=True)
            def admitted():
                descriptors = observe("admitted")
                return descriptors if is_exited(pidfd) else None
            pinned = wait_for("network mutation opened held coordination inode", admitted, timeout=8)
            connection.close()
            connection = None
            evidence.update(stage="disconnected", caller_disconnected=True)
            time.sleep(0.2)
            observe("disconnected")
            assert any(descriptor_identity(harness.server.pid, descriptor) == identity
                       for descriptor in pinned), "caller disconnect released the pending network task"
            evidence["admitted_descriptor_retained"] = True
            fcntl.flock(held, fcntl.LOCK_UN)
            evidence["stage"] = "settlement"
            wait_for("detached network task settled", lambda: all(
                descriptor_identity(harness.server.pid, descriptor) != identity for descriptor in pinned), timeout=70)
            observe("settled")
            evidence["mutation_settled"] = True
        # Caller cancellation may leave higher lifecycle bookkeeping incomplete; explicit Stop finishes it.
        harness.action(guest.vm, "stop", timeout=120)
        tap = "fm" + guest.vm.replace("-", "")[:10]
        assert not Path("/sys/class/net", tap).exists()
        for family, key in (("-4", "address"), ("-6", "address6")):
            assert not any(row.get("dst", "").split("/")[0] == guest.attachment[key]
                for row in rows(family, "route", "show", "table", str(harness.route_table)))
        evidence.update(stage="complete", explicit_stop_cleanup=True)
    except BaseException as error:
        evidence["error"] = f"{type(error).__name__}: {error}"[:4096]
        if connection:
            try:
                connection.sock.settimeout(2)
                response = connection.getresponse()
                evidence["http_response"] = {"status": response.status,
                    "body": response.read(4096).decode(errors="replace")}
            except (OSError, http.client.HTTPException, AttributeError) as response_error:
                evidence["http_response_error"] = str(response_error)[:1024]
        raise
    finally:
        if connection:
            connection.close()
        if pidfd is not None:
            os.close(pidfd)
        try:
            if guest:
                cleanup(("close cancellation guest", guest.close))
        except BaseException as error:
            evidence["cleanup_error"] = f"{type(error).__name__}: {error}"[:4096]
            raise
        finally:
            (harness.results / "routing-cancellation.json").write_text(json.dumps(evidence, indent=2))
    print("PASS network cancellation: actual API disconnect, admitted coordination inode retained, bounded settlement and exact Stop cleanup", flush=True)
