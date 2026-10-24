"""Recovery scenarios observe named hooks or actual exhaustion before recovery."""
import errno
import os
from pathlib import Path
import select
import signal
import socket
import struct
import threading
import time

from contract import Unsupported, json_line
from metrics import descendants, process_record
from oracle import snapshot
from profiles import FAULT_POINTS
from scenarios import observed_sync, sync_converged, validate_reopened, verify_roots
from session import SESSION_UID, Session

BOUNDARIES = FAULT_POINTS


class FaultObserver:
    def __init__(self, root, point):
        self.point = point
        self.path = Path(root) / "fault.sock"
        self.listener = socket.socket(socket.AF_UNIX)
        descriptor = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
        try:
            self.listener.bind(f"/proc/self/fd/{descriptor}/fault.sock")
        finally:
            os.close(descriptor)
        self.listener.listen(8)
        self.listener.settimeout(0.2)
        self.peers, self.lock, self.stop = [], threading.Lock(), threading.Event()
        self.thread = threading.Thread(target=self._accept, daemon=True)
        self.thread.start()

    def _accept(self):
        while not self.stop.is_set():
            try:
                peer, _ = self.listener.accept()
                peer.settimeout(5)
                with self.lock:
                    self.peers.append(peer)
            except socket.timeout:
                pass

    def config(self):
        return {"point": self.point, "occurrence": 1, "socket_path": str(self.path)}

    def observe(self, session):
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            with self.lock:
                readers = list(self.peers)
            ready, _, _ = select.select(readers, [], [], min(0.1, max(0, deadline - time.monotonic())))
            for peer in ready:
                payload = bytearray()
                while not payload.endswith(b"\n"):
                    data = peer.recv(1)
                    if not data:
                        with self.lock:
                            self.peers.remove(peer)
                        peer.close()
                        break
                    payload.extend(data)
                    if len(payload) > 16384:
                        raise ValueError("oversized fault hook event")
                if not payload:
                    continue
                event = json_line(bytes(payload), 16384)
                pid, uid, _ = struct.unpack("3i", peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                if pid != event.get("pid") or uid != SESSION_UID or event.get("point") != self.point:
                    raise AssertionError("fault event differs from Unix peer credentials")
                owned, pending = set(), [session.process.pid]
                while pending:
                    current = pending.pop()
                    if current not in owned:
                        owned.add(current)
                        pending.extend(descendants(current))
                if pid not in owned:
                    raise AssertionError("fault emitter is not an owned probe process")
                return event, peer
        raise Unsupported("named fault was not observed; a timeout does not establish coverage")

    def close(self):
        self.stop.set()
        self.thread.join(timeout=5)
        for peer in self.peers:
            peer.close()
        self.listener.close()
        self.path.unlink(missing_ok=True)


def run_recovery(session, case, expected, source, guests, options, fault=None):
    samples, evidence = [], None
    variant = case.variant
    if variant in BOUNDARIES:
        if variant not in set(session.hello.get("fault_points", [])):
            raise Unsupported("required instrumented fault point unavailable: " + variant)
        if variant == "watch-overflow-observed":
            samples.append(observed_sync(session))
            maximum = int(Path("/proc/sys/fs/inotify/max_queued_events").read_text())
            if maximum > 1_000_000:
                raise Unsupported("inotify queue exceeds the declared churn budget")
            for index in range(maximum * 2 + 1):
                path = source / f"overflow-{index}"
                path.touch()
                path.unlink()
        outcome = {}
        def synchronize():
            try:
                outcome["sample"] = session.measured(attachment=0, allow_error=True, timeout_ms=600000)
            except BaseException as error:
                outcome["error"] = str(error)
        work = threading.Thread(target=synchronize, daemon=True)
        work.start()
        try:
            try:
                evidence, peer = fault.observe(session)
            except BaseException:
                os.killpg(session.process.pid, signal.SIGKILL)
                work.join(timeout=10)
                raise
            if variant == "scan-read-replace":
                if evidence.get("path_truncated") or not evidence.get("path_hex"):
                    raise AssertionError("scan fault did not provide an exact relative path")
                name = bytes.fromhex(evidence["path_hex"])
                if name.startswith(b"/") or b".." in name.split(b"/"):
                    raise AssertionError("unsafe scan boundary path")
                target = os.fsencode(source) + b"/" + name
                from fixtures import write_file
                replacement = os.fsencode(source) + b"/replacement"
                write_file(replacement, 4096, 444)
                os.chown(replacement, SESSION_UID, SESSION_UID)
                os.replace(replacement, target)
                expected = snapshot(source, **options)
                peer.sendall(b"C")
                work.join(timeout=40)
            elif variant == "watch-overflow-observed":
                peer.sendall(b"C")
                work.join(timeout=40)
            else:
                record = process_record(evidence["pid"])
                if record is None:
                    raise AssertionError("fault emitter exited before controlled crash")
                os.kill(record["pid"], signal.SIGKILL)
                work.join(timeout=40)
                if work.is_alive():
                    os.killpg(session.process.pid, signal.SIGKILL)
                    work.join(timeout=10)
                    raise TimeoutError("crashed fault operation did not release its controller thread")
                config = dict(session.config)
                config.pop("fault", None)
                executable = session.process.args[0]
                if "sample" in outcome:
                    samples.append(outcome["sample"])
                session.close()
                with Session(executable, config, session.root / "recovery.log") as recovered:
                    result = recovered_timings(recovered, expected, source, guests, options, samples)
                    return dict(result, fault=evidence, timing_class="fault-instrumented")
            if work.is_alive():
                os.killpg(session.process.pid, signal.SIGKILL)
                work.join(timeout=10)
                raise TimeoutError("resumed fault operation did not complete")
            if "sample" not in outcome:
                raise RuntimeError(outcome.get("error", "fault synchronization did not return evidence"))
            samples.append(outcome["sample"])
        finally:
            if work.is_alive():
                try:
                    os.killpg(session.process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                work.join(timeout=10)
                if work.is_alive():
                    raise RuntimeError("fault controller thread survived bounded cleanup")
    elif variant in ("yield", "cancel"):
        argument = {"yield_after_ms" if variant == "yield" else "cancel_after_ms": 5}
        interrupted = session.measured(attachment=0, allow_error=True, timeout_ms=600000, **argument)
        samples.append(interrupted)
        if interrupted["probe"]["ok"]:
            raise AssertionError("synchronization completed before the requested interruption")
        expected_interruption = "yielded" if variant == "yield" else "canceled"
        if interrupted["probe"].get("interruption") != expected_interruption:
            raise AssertionError("the intended typed interruption was not observed")
    elif variant == "source-disconnect":
        session.require("async")
        operation = session.start()
        session.request("disconnect_source")
        outcome = session.request("poll", operation_id=operation)["result"]
        status = session.request("status")["result"]["worker"]
        if status["source_connected"]:
            raise AssertionError("source disconnection was not observed")
        if outcome.get("done") and outcome.get("outcome", {}).get("ok"):
            raise AssertionError("source operation completed before disconnection")
        session.request("restore_source")
        samples.append({"disconnect_outcome": outcome})
    elif variant == "endpoint-restart":
        samples.append(observed_sync(session))
        session.request("reconnect", attachment=0)
    elif variant == "enospc":
        filler = session.root / "state" / "bounded-fill"
        filled = 0
        try:
            with filler.open("wb", buffering=0) as output:
                while True:
                    try:
                        filled += output.write(bytes(65536))
                    except OSError as error:
                        if error.errno != errno.ENOSPC:
                            raise
                        break
                    if filled > 32 * 1024 * 1024:
                        raise AssertionError("scratch fill exceeded its mounted filesystem budget")
            failed = session.measured(attachment=0, allow_error=True, timeout_ms=600000)
            samples.append(failed)
            if failed["probe"]["ok"]:
                raise AssertionError("full private scratch did not interrupt synchronization")
            evidence = {"kind": "ENOSPC", "fill_bytes": filled, "filesystem_bytes": 32 * 1024 * 1024}
        finally:
            filler.unlink(missing_ok=True)
    else:
        raise ValueError(variant)
    session.request("reopen")
    result = recovered_timings(session, expected, source, guests, options, samples)
    return dict(result, fault=evidence or variant, timing_class="fault-instrumented")


def recovered_timings(session, expected, source, guests, options, samples):
    recovered = sync_converged(session, expected, source, guests, options, samples)
    reopened = validate_reopened(session, samples, range(len(guests)),
        lambda: verify_roots(expected, source, guests, options))
    return {"samples": samples, "initial_sync_wall_ns": next(sample["wall_ns"] for sample in samples if "wall_ns" in sample),
            "recovery_convergence": recovered["initial_convergence"], "post_reopen_validation": reopened}
