"""Engine workloads and independent convergence checks, outside timed generation."""
import contextlib
import base64
import json
import os
from pathlib import Path
import subprocess
import stat
import threading
import time

from contract import Unsupported, clean_environment, owned_root, remove_owned
from fixtures import mutate, special, tree, write_file
from metrics import Sampler
from oracle import Visibility, snapshot, storage_bytes, verify
from session import Session, remaining_seconds
from report import completed_diagnostics, progress, retain_diagnostics


def roots(root, count):
    (root / "state").mkdir(exist_ok=True)
    source = root / "source"
    source.mkdir(exist_ok=True)
    guests = [root / f"guest-{index}" for index in range(count)]
    for guest in guests:
        guest.mkdir(exist_ok=True)
    return source, guests


def observed_sync(session, attachment=0, **arguments):
    started = time.thread_time_ns()
    deadline = getattr(session, "deadline", None)
    timeout = max(1, int(remaining_seconds(deadline)*1000)) if deadline is not None else 600000
    measured = session.measured(attachment=attachment, timeout_ms=min(timeout, 3600000), **arguments)
    measured["controller_thread_cpu_ns"] = time.thread_time_ns() - started
    return measured


class Phase:
    def __init__(self, samples, on_start=None):
        self.samples, self.indices = samples, []
        self.started, self.oracle_ns, self.on_start = None, 0, on_start

    def start(self, origin):
        if self.started is None:
            self.started = origin
            if self.on_start is not None:
                self.on_start(origin)

    def sync(self, session, attachment=0, **arguments):
        sample = observed_sync(session, attachment, on_start=self.start, **arguments)
        self.indices.append(len(self.samples))
        self.samples.append(sample)
        return sample

    def check(self, operation, *args, **kwargs):
        progress("verification")
        started = time.monotonic_ns()
        self.start(started)
        try:
            return operation(*args, **kwargs)
        finally:
            self.oracle_ns += time.monotonic_ns() - started

    def finish(self):
        return {"sync_wall_ns": sum(self.samples[index]["wall_ns"] for index in self.indices),
                "oracle_wall_ns": self.oracle_ns,
                "total_wall_ns": time.monotonic_ns() - self.started,
                "sample_indices": list(self.indices)}


def verify_roots(expected, source, guests, options):
    for path in [source, *guests]:
        verify(path, expected, **options)


def converge(session, expected, source, guests, options, phase):
    for _ in range(8):
        if getattr(session, "deadline", None) is not None:
            remaining_seconds(session.deadline)
        if all(phase.check(lambda: snapshot(path, **options) == expected) for path in [source, *guests]):
            break
        for attachment in range(len(guests)):
            phase.sync(session, attachment)
    phase.check(verify_roots, expected, source, guests, options)
    if getattr(session, "deadline", None) is not None:
        remaining_seconds(session.deadline)
    return phase.finish()


def sync_converged(session, expected, source, guests, options, samples, sentinel=None, attachments=(0,), on_initial=None):
    with Visibility(sentinel) as visibility:
        phase = Phase(samples, visibility.start)
        for attachment in attachments:
            phase.sync(session, attachment)
        result = {"initial_sync_wall_ns": samples[phase.indices[0]]["wall_ns"]}
        if on_initial is not None:
            on_initial(result)
        progress(completed_phases=completed_diagnostics(result))
        result["initial_convergence"] = converge(session, expected, source, guests, options, phase)
        progress(completed_phases=completed_diagnostics(result))
    visible = visibility.observed["first_correct_visibility_ns"]
    if visible is not None and visible > result["initial_convergence"]["total_wall_ns"]:
        visibility.observed["first_correct_visibility_ns"] = None
    return dict(result, **visibility.observed)


def validate_reopened(session, samples, attachments, oracle):
    progress("reopen")
    started = time.monotonic_ns()
    session.request("reopen")
    reopen_ns = time.monotonic_ns() - started
    phase = Phase(samples)
    for attachment in attachments:
        phase.sync(session, attachment)
    phase.check(oracle)
    result = phase.finish()
    result.pop("total_wall_ns")
    return dict(result, reopen_wall_ns=reopen_ns)


def run_case(binary, case, root, log, *, first_sync=False, deadline=None, batch_timing=False):
    progress("generation")
    source, guests = roots(root, case.attachments)
    active = guests[0] if case.direction == "vm-to-host" else source
    held = []
    config = case.config(root)
    if batch_timing:
        if not first_sync or case.mode not in ("local", "protocol") or case.attachments != 1:
            raise ValueError("batch timing requires a single-attachment first-sync diagnostic")
        config["batch_timing"] = True
    options = {"ignored": (b"ignored",) if case.variant == "ignored-churn" else (),
               "file_timestamps": True,
               "max_file_bytes": config["limits"]["max_file_bytes"]}
    generation = time.monotonic_ns()
    if case.family == "recovery" and case.variant not in (
            "yield", "cancel", "source-disconnect", "endpoint-restart", "enospc", "batch-before-ack"):
        write_file(active / "payload", 16 * 1024 * 1024, 100)
    elif case.family == "special":
        held = special(active, case.variant, config["limits"]["max_file_bytes"])
    else:
        tree(active, case.count, case.size, sdk=case.variant == "sdk",
             whole_seconds=case.variant == "whole-seconds", duplicate=case.variant == "duplicate")
        if case.variant in ("symlinks", "sockets"):
            held = special(active, case.variant)
    expected = snapshot(active, **options)
    if case.variant == "protection":
        write_file(root / "outside", 64, 999)
    generation_ns = time.monotonic_ns() - generation
    (root / "expected.json").write_text(json.dumps(expected, separators=(",", ":")))
    result = {"timing_schema": "convergence-v1", "generation_ns": generation_ns,
              "payload_bytes": sum(entry.get("size", 0) for entry in expected.values()),
              "entries": len(expected), "source_storage": storage_bytes(active), "samples": [], "config": config}
    fault = None
    session = None
    mounted = False
    with retain_diagnostics(result):
        try:
            if case.family == "recovery":
                from recovery import BOUNDARIES, FaultObserver
                if case.variant in BOUNDARIES:
                    fault = FaultObserver(root, case.variant)
                    config["fault"] = fault.config()
                if case.variant == "enospc":
                    (root / "state").mkdir(exist_ok=True)
                    subprocess.run(["mount", "-t", "tmpfs", "-o", "size=32m,mode=0700", "none", str(root / "state")],
                                   env=clean_environment(), check=True, timeout=10)
                    mounted = True
            with Session(binary, config, log, live_activity=first_sync, deadline=deadline) as session:
                result["hello"] = session.hello
                if first_sync:
                    session.require("live-activity")
                if case.family == "recovery":
                    from recovery import run_recovery
                    result.update(run_recovery(session, case, expected, source, guests, options, fault))
                    return result
                if case.family == "sharing":
                    result.update(sharing(session, case, expected, source, guests, options, binary, root, log))
                    return result
                first = next(((name, entry) for name, entry in expected.items() if entry["kind"] == "file"), None)
                target = source if case.direction == "vm-to-host" else guests[0]
                sentinel = None if first is None else (os.fsencode(target) + b"/" + base64.b64decode(first[0]),
                    first[1]["sha256"], first[1]["size"])
                result.update(sync_converged(session, expected, source, guests, options, result["samples"], sentinel,
                                             on_initial=result.update))
                if first_sync:
                    if batch_timing:
                        result["oracle_status"] = "passed"
                    return result
                if case.variant == "protection":
                    result.update(protection(session, source, guests[0], active, expected, options,
                                             root / "outside", result["samples"]))
                    return result
                if case.family == "idle":
                    result.update(idle(session, case, source, guests, expected, options, result["samples"]))
                elif case.family == "interactive":
                    result.update(interactive(session, case, source, guests, options, result["samples"]))
                    expected = snapshot(active, **options)
                elif case.family == "conflict":
                    write_file(source / "d0000/f000000", 4096, 777)
                    write_file(guests[0] / "d0000/f000000", 4096, 888)
                    expected = snapshot(source if case.policy == "host-wins" else guests[0], **options)
                    conflict = sync_converged(session, expected, source, guests, options, result["samples"])
                    result["conflict_convergence"] = conflict["initial_convergence"]
                if case.family != "conflict":
                    result["final_convergence"] = converge(session, expected, source, guests, options, Phase(result["samples"]))
                result["post_reopen_validation"] = validate_reopened(session, result["samples"], range(len(guests)),
                    lambda: verify_roots(expected, source, guests, options))
                result["final_status"] = session.request("status")["result"]
                result["destination_storage"] = [storage_bytes(guest) for guest in guests]
                if case.family == "special" and case.variant == "sparse":
                    for path in [source, *guests]:
                        info = (path / "sparse").stat()
                        if info.st_blocks * 512 >= info.st_size // 2:
                            raise AssertionError("sparse destination lost its holes")
                if case.variant in ("sockets", "oversized"):
                    result["skipped_oracle"] = skipped(session, case, active, guests, config)
            return result
        finally:
            if batch_timing and session is not None and getattr(session, "batch", None) is not None:
                result["batch_attribution"] = session.batch.evidence()
            progress("cleanup", completed_phases=completed_diagnostics(result))
            if fault:
                fault.close()
            if mounted:
                subprocess.run(["umount", str(root / "state")], env=clean_environment(), check=True, timeout=10)
            for item in held:
                item.close()


def idle(session, case, source, guests, expected, options, samples):
    progress("idle")
    audit = session.hello.get("audit_interval_ms")
    if not isinstance(audit, int) or audit <= 0:
        raise Unsupported("probe does not report the actual full-audit interval")
    stop = threading.Event()
    churn = None
    if case.variant == "ignored-churn":
        ignored = source / "ignored"
        ignored.mkdir()
        def write_ignored():
            ordinal = 0
            while not stop.wait(0.05):
                write_file(ignored / "changing", 1024, ordinal)
                ordinal += 1
        churn = threading.Thread(target=write_ignored, daemon=True)
        churn.start()
    indices = []
    sampler = Sampler(session.pids(), session.root / "state")
    try:
        for _ in range(3):
            deadline = time.monotonic() + audit / 1000 + 0.05
            while time.monotonic() < deadline:
                sample = observed_sync(session)
                indices.append(len(samples))
                samples.append(sample)
                progress("idle")
                time.sleep(min(5, max(0, deadline - time.monotonic())))
        progress("verification")
        for path in [source, *guests]:
            verify(path, expected, **options)
    finally:
        stop.set()
        if churn:
            churn.join(timeout=10)
        processes = sampler.finish()
    return {"idle_sample_indices": indices, "idle_processes": processes, "audit_intervals": 3, "audit_interval_ms": audit}


def interactive(session, case, source, guests, options, samples):
    active = guests[0] if case.direction == "vm-to-host" else source
    target = source if case.direction == "vm-to-host" else guests[0]
    edits = []
    for ordinal in range(20):
        mutate(active, case.variant, ordinal)
        expected = snapshot(active, **options)
        sentinel = None
        if case.variant == "edit":
            relative = f"d{ordinal // 256:04}/f{ordinal:06}"
            from contract import digest
            sentinel = target / relative, digest(active / relative), (active / relative).stat().st_size
        edits.append(sync_converged(session, expected, source, guests, options, samples, sentinel))
    return {"interactive_samples": edits}


def sharing(session, case, expected, source, guests, options, binary, root, log):
    session.require("async")
    samples = []
    result = sync_converged(session, expected, source, guests, options, samples, attachments=range(len(guests)))
    if case.variant == "independent":
        other_root = owned_root(root, "independent")
        try:
            other_source, other_guests = roots(other_root, 1)
            tree(other_source, 1, 4096)
            other_expected = snapshot(other_source)
            config = case.config(other_root)
            with Session(binary, config, str(log) + ".peer") as peer:
                write_file(source / "bulk-added", 128 * 1024 * 1024, 901)
                expected = snapshot(source, **options)
                bulk = session.start()
                tiny = peer.measured(attachment=0, timeout_ms=600000)
                tiny["tiny_operation_ns"] = tiny["wall_ns"]
                session.wait(bulk)
                verify(other_guests[0], other_expected)
                samples.append(tiny)
        finally:
            remove_owned(other_root, root)
    else:
        write_file(guests[0] / "bulk-added", 128 * 1024 * 1024, 901)
        write_file(guests[-1] / "tiny-added", 64, 902)
        from oracle import encode
        expected = dict(expected)
        expected[encode(b"bulk-added")] = snapshot(guests[0], **options)[encode(b"bulk-added")]
        expected[encode(b"tiny-added")] = snapshot(guests[-1], **options)[encode(b"tiny-added")]
        sampler = Sampler(session.pids(), root / "state")
        started = time.monotonic_ns()
        try:
            bulk = session.start(0)
            tiny = session.start(len(guests) - 1)
            session.wait(tiny)
            tiny_ns = time.monotonic_ns() - started
            session.wait(bulk)
        finally:
            sampled = sampler.finish()
        samples.append({"tiny_operation_ns": tiny_ns, "processes": sampled,
                        "queue_ns": None, "yield_ns": None})
    if case.variant != "independent":
        # Both generated additions must survive before the final all-attachment reconciliation.
        from contract import digest
        if digest(source / "bulk-added") != digest(guests[0] / "bulk-added") or digest(source / "tiny-added") != digest(guests[-1] / "tiny-added"):
            raise AssertionError("concurrent worker additions were lost")
    result["final_convergence"] = converge(session, expected, source, guests, options, Phase(samples))
    result["post_reopen_validation"] = validate_reopened(session, samples, range(len(guests)),
        lambda: verify_roots(expected, source, guests, options))
    return dict(result, samples=samples, final_status=session.request("status")["result"])


def skipped(session, case, active, guests, config):
    outcome = session.request("sync", attachment=0, timeout_ms=600000)["result"]
    diagnostics = outcome.get("result", {})
    issues = diagnostics.get("issues", {})
    if diagnostics.get("skipped_count", 0) < 160 or any(len(values) > 64 for values in issues.values()):
        raise AssertionError(f"missing or unbounded skipped diagnostics: {diagnostics}")
    if case.variant == "oversized":
        for index in range(160):
            if (active / f"oversized-{index:03}").stat().st_size != config["limits"]["max_file_bytes"] + 1:
                raise AssertionError("skipped oversized source changed")
    source = Path(config["root"]) / "source"
    destinations = [source] if active != source else guests
    prefix = "oversized" if case.variant == "oversized" else "socket"
    for index in range(160):
        name = f"{prefix}-{index:03}"
        if case.variant == "sockets" and not stat.S_ISSOCK((active / name).lstat().st_mode):
            raise AssertionError("skipped source socket changed type")
        if any(os.path.lexists(destination / name) for destination in destinations):
            raise AssertionError("skipped path was copied to a destination")
    return diagnostics


def protection(session, source, guest, active, expected, options, outside, samples):
    from contract import digest
    from oracle import encode
    from fixtures import block
    import hashlib
    outside_sha = hashlib.sha256(block(999, 0)[:64]).hexdigest()
    if digest(outside) != outside_sha:
        raise AssertionError("destination replacement wrote through an external hardlink")
    passive = source if active == guest else guest
    (passive / "external-hardlink").unlink()
    os.link(outside, passive / "external-hardlink")
    (active / "retained-size").unlink()
    with (active / "retained-size").open("wb") as file:
        file.truncate(options["max_file_bytes"] + 1)
    (active / "retained-link").unlink()
    os.symlink("../outside", active / "retained-link")
    write_file(active / "healthy-change", 64, 403)
    filtered = dict(options, ignored=(b"retained-link",))
    active_expected = snapshot(active, **filtered)
    passive_expected = dict(expected)
    passive_expected[encode(b"external-hardlink")] = dict(expected[encode(b"external-hardlink")],
        sha256=outside_sha, modified_ns=outside.stat().st_mtime_ns)
    passive_expected[encode(b"healthy-change")] = active_expected[encode(b"healthy-change")]
    result = {}
    for reopened in (False, True):
        reopen_ns = None
        if reopened:
            started = time.monotonic_ns()
            session.request("reopen")
            reopen_ns = time.monotonic_ns() - started
        phase = Phase(samples)
        sample = phase.sync(session)
        def check():
            verify(active, active_expected, **filtered)
            verify(passive, passive_expected, **options)
            if digest(outside) != outside_sha:
                raise AssertionError("unsafe symlink escaped its filesystem endpoint")
            if (active / "retained-size").stat().st_size != options["max_file_bytes"] + 1:
                raise AssertionError("skipped oversized source was removed or rewritten")
            if sample["probe"].get("result", {}).get("skipped_count", 0) < 2:
                raise AssertionError("oversized and unsafe-link protection did not report both skipped paths")
        phase.check(check)
        timing = phase.finish()
        if reopened:
            timing.pop("total_wall_ns")
            timing["reopen_wall_ns"] = reopen_ns
        result["post_reopen_validation" if reopened else "protection_convergence"] = timing
    return dict(result, protection="retained destination after oversized/unsafe-link replacement; external hardlink and symlink confinement")
