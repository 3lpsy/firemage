"""One bounded full-tree resource proof using the production confined worker."""
import json
import sys
import time

from contract import cleanup_phase, ensure_running
from fixtures import tree
from metrics import Sampler
from oracle import snapshot, storage_bytes
from report import progress, retain_diagnostics
from scenarios import roots, verify_roots
from session import Session, remaining_seconds
from worker_memory import WriterTracker, validate_evidence


def request(session, command, deadline, **arguments):
    return session.request(command, timeout=min(30, remaining_seconds(deadline)), **arguments)["result"]


def healthy(status):
    worker = status["worker"]
    if (worker.get("attachments") != 1 or not worker.get("source_connected") or worker.get("source_failed")
            or worker.get("error") or worker.get("failed_attachments") or worker.get("attachment_errors")
            or worker.get("attachment_states") != {"guest-0": "live"}):
        raise RuntimeError("committed worker is not healthy: " + json.dumps(worker)[:2048])


def observed_status(session, deadline, operation, sequence):
    worker = request(session, "status", deadline)["worker"]
    activity = worker.get("activity") if worker.get("active_attachment") == "guest-0" else None
    value = {"schema": 1, "scope": "current-worker-status", "attachment": "guest-0",
             "operation_id": operation, "sequence": sequence, "observed_monotonic_ns": time.monotonic_ns(),
             "state": worker.get("attachment_states", {}).get("guest-0"), "revision": worker["revision"],
             "active_attachment": worker.get("active_attachment"), "activity": activity,
             "error": str(worker["error"])[:512] if worker.get("error") else None}
    progress("sync", worker_status=value)


def background_sync(session, deadline):
    started = time.monotonic_ns()
    attempts, sequence, last_status = [], 0, None
    sample = {"wall_ns": 0, "resumed_passes": [], "probe": {"ok": False, "error": "worker did not return"}}
    session.samples.append(sample)
    try:
        for _ in range(64):
            ensure_running()
            admitted = request(session, "background_start", deadline)
            operation = admitted.get("operation_id")
            if not isinstance(operation, str) or not 0 < len(operation) <= 128:
                raise ValueError("invalid background operation identity")
            session.operations[operation] = 0
            progress("sync", attempt=len(attempts)+1, worker_status=None)
            while True:
                ensure_running()
                remaining_seconds(deadline)
                if last_status is None or time.monotonic()-last_status >= 1:
                    sequence += 1
                    observed_status(session, deadline, operation, sequence)
                    last_status = time.monotonic()
                value = request(session, "poll", deadline, operation_id=operation)
                if type(value.get("done")) is not bool:
                    raise ValueError("invalid background completion response")
                if value["done"]:
                    outcome = value["outcome"]
                    attempts.append(outcome)
                    sample.update(probe=outcome, resumed_passes=attempts[:-1])
                    request(session, "acknowledge", deadline, operation_id=operation)
                    session.operations.pop(operation)
                    state = outcome.get("result", {}).get("worker_result", {}).get("state")
                    if state == "yielded":
                        break
                    if state != "committed" or outcome.get("ok") is not True:
                        raise RuntimeError("background worker did not commit: " + json.dumps(outcome)[:2048])
                    healthy(request(session, "status", deadline))
                    return sample
                time.sleep(min(0.25, remaining_seconds(deadline)))
        raise RuntimeError("background synchronization exceeded 64 admissions")
    finally:
        sample["wall_ns"] = time.monotonic_ns()-started


def cancel_outstanding(session):
    deadline = time.monotonic()+5
    for operation in list(session.operations):
        request(session, "cancel", deadline, operation_id=operation)
        while True:
            value = request(session, "poll", deadline, operation_id=operation)
            if value.get("done") is True:
                request(session, "acknowledge", deadline, operation_id=operation)
                session.operations.pop(operation)
                break
            time.sleep(min(0.05, remaining_seconds(deadline)))


def bind_writer(tracker, deadline):
    while True:
        ensure_running()
        if (key := tracker.bind()) is not None:
            return key
        time.sleep(min(0.02, remaining_seconds(deadline)))


def run_worker_diagnostic(binary, case, root, log, *, deadline):
    if case.mode != "worker" or case.direction != "vm-to-host" or case.attachments != 1 or case.variant != "sdk":
        raise ValueError("worker resource proof requires one guest-to-host SDK attachment")
    progress("generation")
    source, guests = roots(root, 1)
    config = case.config(root)
    options = {"file_timestamps": True, "max_file_bytes": config["limits"]["max_file_bytes"]}
    generated = time.monotonic_ns()
    tree(guests[0], case.count, case.size, sdk=True)
    expected = snapshot(guests[0], **options)
    (root / "expected.json").write_text(json.dumps(expected, separators=(",", ":")))
    result = {"timing_schema": "convergence-v1", "generation_ns": time.monotonic_ns()-generated,
              "payload_bytes": sum(entry.get("size", 0) for entry in expected.values()), "entries": len(expected),
              "source_storage": storage_bytes(guests[0]), "samples": [], "oracle_status": "pending"}
    session, sampler, tracker, cleanup_error = None, None, WriterTracker(), None
    with retain_diagnostics(result):
        try:
            setup = time.monotonic_ns()
            session = Session(binary, config, log, deadline=deadline)
            result["session_setup_ns"] = time.monotonic_ns()-setup
            session.require("worker", "background-start", "poll", "reopen")
            sampler = Sampler([{"pid": session.process.pid, "role": "probe"}], root / "state", worker_tracker=tracker)
            initial = bind_writer(tracker, deadline)
            for phase in ("initial_convergence", "post_reopen_validation"):
                if phase == "post_reopen_validation":
                    progress("reopen", worker_status=None)
                    reopened = time.monotonic_ns()
                    request(session, "reopen", deadline)
                    reopen_wall = time.monotonic_ns()-reopened
                    tracker.ensure_exited(initial)
                    current = bind_writer(tracker, deadline)
                else:
                    current = initial
                started = time.monotonic_ns()
                sample = background_sync(session, deadline)
                index = len(result["samples"])
                result["samples"].append(sample)
                if phase == "initial_convergence":
                    result["initial_sync_wall_ns"] = sample["wall_ns"]
                progress("verification", worker_status=None)
                checked = time.monotonic_ns()
                verify_roots(expected, source, guests, options)
                oracle_wall = time.monotonic_ns()-checked
                remaining_seconds(deadline)
                tracker.checkpoint(current)
                result[phase] = {"sync_wall_ns": sample["wall_ns"], "oracle_wall_ns": oracle_wall,
                                 "sample_indices": [index], "total_wall_ns": time.monotonic_ns()-started}
                if phase == "post_reopen_validation":
                    result[phase]["reopen_wall_ns"] = reopen_wall
                progress(completed_phases={key: result[key] for key in ("initial_convergence", "post_reopen_validation") if key in result})
            result["oracle_status"] = "passed"
        finally:
            earlier = sys.exception()
            with cleanup_phase(check_case=False):
                if session is not None:
                    try:
                        cancel_outstanding(session)
                    except Exception as error:
                        tracker.fail("background cancellation: " + str(error))
                    try:
                        session.close()
                        for key in tracker.bound:
                            tracker.ensure_exited(key)
                    except Exception as error:
                        cleanup_error = error
                        tracker.fail("worker cleanup: " + str(error))
                if sampler is not None:
                    try:
                        result["processes"] = sampler.finish()
                        if result["processes"].get("error"):
                            tracker.fail(result["processes"]["error"])
                    except Exception as error:
                        cleanup_error = cleanup_error or error
                        tracker.fail("worker sampler: " + str(error))
                result["worker_memory"] = tracker.finish()
                progress(worker_memory=result["worker_memory"], worker_status=None)
                if earlier is not None and session is not None:
                    earlier.benchmark_samples = session.samples
                if cleanup_error is not None:
                    error = RuntimeError("worker cleanup unconfirmed: " + str(cleanup_error))
                    error.benchmark_retain_root = True
                    error.benchmark_samples = session.samples if session else []
                    raise error from earlier
        ensure_running()
        validate_evidence(result["worker_memory"], complete=True)
        return result
