#!/usr/bin/env python3
"""Run the full generated sync matrix inside disposable private Linux namespaces."""
import argparse
import grp
import json
import os
from pathlib import Path
import pwd
import resource
import signal
import subprocess
import sys
import tempfile
import time

from contract import (RetainBundle, StopRequested, Unsupported, bundle_manifest, clean_environment,
                      cleanup_phase, digest, ensure_running, executable_preflight, interrupted,
                      is_case_expired, owned_root, prerequisites, remove_owned, reset_case_expiry,
                      staged_bundle, stop_group, stop_signal)
from fixtures import GENERATOR
from objects import run_objects
from profiles import GUEST_CASES, SHARDS, SHARD_SCHEMA, execution_case, execution_records, execution_scope, execution_metadata, full_matrix, selected_cases, selection_metadata
from recovery import BOUNDARIES
from report import LiveProgress, atomic_json, compact, completed_diagnostics, completion_line, progress, summarize
from scenarios import run_case
from session import SESSION_UID, drop_identity
from worker_diagnostic import run_worker_diagnostic


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--results", required=True, type=Path)
    parser.add_argument("--fixtures", type=Path, default=Path("/opt/firemage/fixtures"))
    parser.add_argument("--confirm", action="store_true")
    parser.add_argument("--shard", required=True, choices=SHARDS)
    parser.add_argument("--case", default="", help="Exact complete engine case within the selected shard")
    parser.add_argument("--mode", choices=("acceptance", "first-sync", "worker-memory"), default="acceptance")
    parser.add_argument("--revision", choices=("candidate", "baseline", "instrumented-candidate"), default="candidate")
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--parent-netns", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.confirm:
        parser.error("--confirm is required for disposable-host resource changes")
    try:
        execution_scope(args.shard, args.case, args.mode, args.revision)
    except ValueError as error:
        parser.error(str(error))
    args.bundle = args.bundle.resolve(strict=True)
    args.fixtures = args.fixtures.resolve()
    args.results.mkdir(parents=True, exist_ok=True)
    args.results = args.results.resolve(strict=True)
    return args


def validate_identity():
    if any(entry.pw_uid == SESSION_UID for entry in pwd.getpwall()) or any(entry.gr_gid == SESSION_UID for entry in grp.getgrall()):
        raise RuntimeError("benchmark session identity is occupied")
    for path in (Path("/etc/subuid"), Path("/etc/subgid")):
        if path.exists():
            for line in path.read_text().splitlines():
                if line and not line.startswith("#"):
                    _, start, count = line.rsplit(":", 2)
                    if int(start) <= SESSION_UID < int(start) + int(count):
                        raise RuntimeError("benchmark session identity overlaps a subordinate identity range")


def child(args, manifest):
    mode, selected_revision = getattr(args, "mode", "acceptance"), getattr(args, "revision", "candidate")
    execution_scope(args.shard, args.case, mode, selected_revision)
    if os.readlink("/proc/self/ns/net") == args.parent_netns:
        raise RuntimeError("measurement child did not enter a private network namespace")
    subprocess.run(["mount", "--make-rprivate", "/"], check=True, env=clean_environment(), timeout=10)
    subprocess.run(["ip", "link", "set", "lo", "up"], check=True, env=clean_environment(), timeout=10)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_NOFILE, (4096, 4096))
    resource.setrlimit(resource.RLIMIT_AS, (2 * 1024 ** 3, 2 * 1024 ** 3))
    validate_identity()
    resources = manifest.get("resources", {})
    memory = int(next(line.split()[1] for line in Path("/proc/meminfo").read_text().splitlines() if line.startswith("MemTotal:"))) * 1024
    if resources != {"cpu_count": 4, "memory_mb": 8192} or os.cpu_count() != 4 or not 7 * 1024 ** 3 <= memory <= 8 * 1024 ** 3:
        raise RuntimeError("allocation does not match full-v1 resources: 4 CPUs and nominal 8 GiB RAM")
    report = {"schema": 1, "status": "running", "profile": "full-v1", "manifest": manifest,
              "shard": args.shard, "shard_schema": SHARD_SCHEMA,
              "generator": GENERATOR, "generator_sha256": digest(Path(__file__).with_name("fixtures.py")),
              "records": [], "summary": {}, **execution_metadata(args.shard, args.case, mode, selected_revision),
              "unavailable_metrics": ["physical host I/O pressure", "syscall counts and sync latency",
                  "watch/cache miss reasons without instrumentation", "exact worker operation activity history"],
              "worker_activity_scope": "current-at-completion-poll, excluded from exact operation counter comparisons"}
    if args.case:
        report["selected_status"] = "failed"
    scratch = Path(tempfile.mkdtemp(prefix="fm-bench-", dir="/var/tmp"))
    scratch.chmod(0o711)
    start = time.monotonic()
    live = LiveProgress(args.results / "benchmark-live.json", shard=args.shard, case=args.case,
                        execution_mode=mode, diagnostic_revision=selected_revision)
    try:
        report["environment"] = prerequisites(args.fixtures, scratch,
            guest=args.shard == "guests", objects=args.shard == "objects")
        report["environment"]["bundle_execution"] = {
            "path": str(args.bundle), "manifest_sha256": digest(args.bundle / "benchmark.json"),
            "session_uid": SESSION_UID, "checks": executable_preflight(args.bundle, drop_identity)}
        if manifest.get("workload_profile") != "full-v1":
            raise ValueError("only the reviewed full-v1 profile is supported")
        for case_index, case in enumerate(full_matrix()):
            if case.name not in report["required_cases"] or args.shard == "guests":
                continue
            fixture = case
            case = execution_case(case, mode)
            instrumented = case.family == "recovery" and case.variant in BOUNDARIES
            for pair in range(1 if instrumented or mode != "acceptance" else case.pairs):
                revisions = ["instrumented-candidate"] if instrumented else (
                    ["baseline", "candidate"] if pair % 2 == 0 else ["candidate", "baseline"])
                if mode != "acceptance":
                    revisions = [selected_revision]
                for revision in revisions:
                    ensure_running()
                    if time.monotonic() - start >= 90 * 60:
                        raise TimeoutError("engine shard exceeded its 90-minute budget")
                    name = f"c{case_index:03}-p{pair}-{revision[0]}"
                    root = owned_root(scratch, name)
                    binary = args.bundle / {"baseline": "firemage-mount-bench-baseline",
                        "candidate": "firemage-mount-bench", "instrumented-candidate": "firemage-mount-bench-faults"}[revision]
                    record = {"case": case.name, "family": case.family, "mode": case.mode,
                              "revision": revision, "pair": pair, "status": "failed", "case_config": case.metadata()}
                    if mode != "acceptance":
                        record["scope"] = "diagnostic"
                    if mode == "worker-memory":
                        record.update(fixture_config=fixture.metadata(), binary=binary.name,
                                      binary_sha256=manifest["files"][binary.name]["sha256"])
                    batch_timing = mode == "first-sync" and revision == "instrumented-candidate"
                    if batch_timing:
                        record.update(instrumented=True, binary=binary.name,
                                      binary_sha256=manifest["files"][binary.name]["sha256"])
                    case_started = time.monotonic_ns()
                    label = "diagnostic iteration" if mode != "acceptance" else "pair"
                    print(f"Benchmark {case.name}: {revision}, {label} {pair + 1}", flush=True)
                    remaining = 90 * 60 - (time.monotonic() - start)
                    case_seconds = min(3600 if mode != "acceptance" else case.timeout, int(remaining))
                    case_deadline = time.monotonic() + max(1, case_seconds)
                    progress("generation", case=case.name, revision=revision, pair=pair,
                             deadline=case_deadline, activity=None, activity_received_ns=None,
                             activity_available=False, completed_phases={}, row_status="running")
                    signal.alarm(max(1, case_seconds))
                    try:
                        log = args.results / f"bench-{name}.log"
                        if mode == "worker-memory":
                            result = run_worker_diagnostic(binary, case, root, log, deadline=case_deadline)
                        else:
                            result = run_objects(binary, case, root, log, args.fixtures) if case.family == "objects" else run_case(binary, case, root, log, **(dict(first_sync=True, deadline=case_deadline, batch_timing=batch_timing) if mode == "first-sync" else {}))
                        ensure_running()
                        record.update(status="passed", result=compact(result))
                        if batch_timing and result.get("batch_attribution", {}).get("status") != "complete":
                            record.update(status="incomplete", error="Requested batch attribution is incomplete; retained oracle and timing evidence")
                    except (Exception, StopRequested) as error:
                        if isinstance(error, Unsupported):
                            record.update(status="incomplete", error=str(error)[:4096])
                        else:
                            record["error"] = f"{type(error).__name__}: {error}"[:4096]
                        if hasattr(error, "benchmark_diagnostics"):
                            record["failure_diagnostics"] = error.benchmark_diagnostics
                        if hasattr(error, "benchmark_attribution"):
                            record["failure_batch_attribution"] = error.benchmark_attribution
                        if hasattr(error, "benchmark_worker_memory"):
                            record["failure_worker_memory"] = error.benchmark_worker_memory
                        if getattr(error, "benchmark_retain_root", False):
                            record["retained_scratch"] = str(root)
                        if hasattr(error, "benchmark_samples"):
                            record["failure_samples"] = error.benchmark_samples
                            record["failure_sample_scope"] = "diagnostic only; the case failed validation or cleanup"
                        elif hasattr(error, "sample"):
                            record["failure_sample"] = error.sample
                        if isinstance(error, StopRequested):
                            record["stop_signal"] = error.signal
                            raise
                    finally:
                        with cleanup_phase(check_case=False):
                            progress("cleanup")
                            signal.alarm(0)
                            try:
                                if not record.get("retained_scratch"):
                                    remove_owned(root, scratch)
                            except Exception as error:
                                record.update(status="failed", cleanup_error=str(error)[:4096])
                            if stop_signal() is not None:
                                record.update(status="failed", stop_signal=stop_signal())
                            if is_case_expired():
                                record.update(status="failed", case_timeout=True)
                            record["case_elapsed_ns"] = time.monotonic_ns() - case_started
                            report["records"].append(record)
                            report["summary"] = summarize(report["records"])
                            atomic_json(args.results / "performance.json", report)
                            if ((is_case_expired() and not record.get("case_timeout")) or
                                (stop_signal() is not None and "stop_signal" not in record)):
                                record["status"] = "failed"
                                if is_case_expired():
                                    record["case_timeout"] = True
                                if stop_signal() is not None:
                                    record["stop_signal"] = stop_signal()
                                report["summary"] = summarize(report["records"])
                                atomic_json(args.results / "performance.json", report)
                            progress("case-complete", row_status=record["status"],
                                     completed_phases=completed_diagnostics(record.get("result", {})) or record.get("failure_diagnostics", {}),
                                     error=record.get("cleanup_error") or record.get("error"))
                            print(completion_line(record), flush=True)
                            reset_case_expiry()
        ensure_running()
        actual = [(item["case"], item["pair"], item["revision"]) for item in report["records"]]
        required = execution_records(args.shard, args.case, mode, selected_revision)
        if len(actual) != len(set(actual)) or actual != required:
            raise AssertionError("shard evidence does not contain every required case, pair and revision in order")
        success = all(item["status"] == "passed" for item in report["records"])
        if args.shard == "guests":
            progress("guests", deadline=time.monotonic()+1800)
            command = [str(args.bundle / "firemage-tests-infra"), "--binary", str(args.bundle / "firemage"),
                       "--benchmark-bundle", str(args.bundle),
                       "--suite", "mount-bench", "--confirm", "--fixtures-dir", str(args.fixtures),
                       "--results-dir", str(args.results)]
            environment = dict(clean_environment(), FIREMAGE_GUEST_BIN_PATH=str(args.bundle / "firemage-guest"))
            with (args.results / "bench-guests.log").open("wb") as log:
                process = subprocess.Popen(command, env=environment, stdout=log, stderr=log, start_new_session=True)
                try:
                    code = process.wait(timeout=1800)
                finally:
                    stop_group(process)
            ensure_running()
            guest_path = args.results / "guest-performance.json"
            report["guests"] = json.loads(guest_path.read_text()) if guest_path.exists() else {"status": "failed", "error": "guest entrypoint did not write evidence"}
            names = {item["name"] for item in report["guests"].get("cases", [])}
            success = code == 0 and report["guests"].get("status") == "passed" and set(GUEST_CASES) <= names
            if len(report["guests"].get("cases", [])) != len(GUEST_CASES) or names != set(GUEST_CASES):
                success = False
        report["status"] = ("diagnostic" if mode != "acceptance" else "partial" if args.case else "passed") if success else "failed"
    except BaseException as error:
        report.update(status="failed", error=f"{type(error).__name__}: {error}"[:4096])
    finally:
        with cleanup_phase():
            report["elapsed_ns"] = int((time.monotonic() - start) * 1_000_000_000)
            if not any(scratch.iterdir()):
                scratch.rmdir()
            else:
                report.update(status="failed", retained_scratch=str(scratch))
            if stop_signal() is not None:
                report.update(status="failed", stop_signal=stop_signal())
            progress("complete", row_status=report["status"], deadline=None)
            try:
                live.close()
            except Exception as error:
                report.update(status="failed", telemetry_error=str(error)[:512])
            if mode != "acceptance":
                report["diagnostic_status"] = "passed" if report["status"] == "diagnostic" else "failed"
            if args.case:
                report["selected_status"] = "passed" if report["status"] in ("partial", "diagnostic") else "failed"
            atomic_json(args.results / "performance.json", report)
    ensure_running()
    return 0 if report["status"] in ("passed", "partial", "diagnostic") else 1


def main():
    args = arguments()
    args.mode, args.revision = getattr(args, "mode", "acceptance"), getattr(args, "revision", "candidate")
    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGALRM):
        signal.signal(number, interrupted)
    try:
        manifest = bundle_manifest(args.bundle)
        if args.inside:
            return child(args, manifest)
        if os.geteuid() == SESSION_UID:
            raise RuntimeError("benchmark staging owner must differ from the session identity")
        environment = clean_environment()
        with staged_bundle(args.bundle, manifest) as bundle:
            command = ["unshare", "--net", "--mount", "--pid", "--fork", "--mount-proc", "python3", "-B",
                       str(bundle / "scripts/bench/run.py"), "--bundle", str(bundle),
                       "--results", str(args.results), "--fixtures", str(args.fixtures), "--confirm", "--inside",
                       "--parent-netns", os.readlink("/proc/self/ns/net"), "--shard", args.shard,
                       "--case", args.case, "--mode", args.mode, "--revision", args.revision]
            if os.geteuid() != 0:
                command = ["sudo", "-n", "env", "-i", *[f"{key}={value}" for key, value in environment.items()], *command]
            process = subprocess.Popen(command, env=environment, cwd=bundle, start_new_session=True)
            try:
                code = process.wait(timeout=100 * 60)
            finally:
                try:
                    stop_group(process)
                except BaseException as error:
                    raise RetainBundle(f"namespace process-group cleanup failed: {error}") from error
        ensure_running()
        return code
    except BaseException as error:
        existing = args.results / "performance.json"
        failure = json.loads(existing.read_text()) if existing.exists() else {
            "schema": 1, "shard": args.shard, "shard_schema": SHARD_SCHEMA, "profile": "full-v1",
            **execution_metadata(args.shard, args.case, args.mode, args.revision), "records": []}
        failure.update(status="failed", controller_error=f"{type(error).__name__}: {error}"[:4096])
        if args.case:
            failure["selected_status"] = "failed"
        if stop_signal() is not None:
            failure["stop_signal"] = stop_signal()
        atomic_json(existing, failure)
        print(f"Benchmark failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
