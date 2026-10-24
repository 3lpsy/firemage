"""Focused stdlib tests for deterministic generation, independent oracles and boundaries."""
import contextlib
import copy
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest import mock

import contract
from contract import (BASELINE, BINARIES, SCRIPTS, StopRequested, bundle_manifest, digest,
                      executable_preflight, json_line, owned_root, remove_owned, staged_bundle)
from fixtures import block, special, tree, write_file
from oracle import encode, mismatch, snapshot, verify
from profiles import (Case, FAULT_POINTS, GUEST_CASES, SHARDS, expected_records, full_matrix,
                      selected_cases, selection_metadata, shard_inventory, execution_scope, execution_records, execution_metadata)
from session import Session, SyncFailure
from report import completed_diagnostics, completion_line, retain_diagnostics, summarize
import oracle
import scenarios
from metrics import BatchTiming
from report import BATCH_SCHEMA, BATCH_PHASES, validate_batch_evidence, validate_batch_observation


def batch_packet(pid=11, role="coordinator", sequence=1, stamp=100, finished=0, active=0, dropped=0):
    started = finished + active
    phases = dict.fromkeys(BATCH_PHASES, 0)
    phases["flush_ns"] = finished * 50
    snapshot = dict(schema=1, started_batches=started, finished_batches=finished, active_batches=active,
        returned_success_batches=finished, prepared_batches=finished, single_slot_batches=0,
        declared_batch_sizes=[started] + [0]*31, batch_wall_ns=finished*60, unattributed_wall_ns=finished*10,
        phases=phases, file_flushes=dict(calls=finished, returned_errors=0, unwinds=0, wall_ns_sum=finished*80),
        admissions=dict(concurrent=finished, one_file=0, busy=0, spawn_failed=0), saturated=False)
    return dict(schema=1, type="batch-timing", role=role, pid=pid, proc_starttime=pid*10,
        instance=f"{pid:08x}-0000-4000-8000-000000000001", attachment=0 if role == "endpoint" else None,
        sequence=sequence, snapshot_start_ns=stamp, dropped=dropped, snapshot=snapshot, error=None)


def batch_owners(endpoint=22):
    return [dict(pid=11, proc_starttime=110, role="coordinator"),
            dict(pid=endpoint, proc_starttime=endpoint*10, role="endpoint", attachment=0)]


class FakeSampler:
    def __init__(self, *_):
        pass

    def finish(self):
        return {"scope": "test"}


class TimedSession:
    def __init__(self, durations):
        self.now, self.completed = 100, 0
        self.durations = iter(durations)

    def measured(self, *, on_start, **_):
        self.now += 5
        on_start(self.now)
        elapsed = next(self.durations)
        self.now += elapsed
        self.completed += 1
        return {"wall_ns": elapsed, "resumed_passes": [{"elapsed_ns": 999}]}

    def request(self, command):
        assert command == "reopen"
        self.now += 7


class CorpusTests(unittest.TestCase):
    def setUp(self):
        for name, value in (("_stop_signal", None), ("_case_expired", False), ("_cleanup_depth", 0)):
            patch = mock.patch.object(contract, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def test_first_sync_scope_keeps_full_sdk_and_runs_one_revision(self):
        for revision in ("candidate", "baseline"):
            name = "generated-sdk"
            self.assertEqual(execution_records("idle-b", name, "first-sync", revision), [(name, 0, revision)])
            code, report, count, _ = self.child_fixture([{"samples": [{"wall_ns": 1}]}],
                case_name=name, mode="first-sync", revision=revision)
            self.assertEqual((code, count, report["status"], report["diagnostic_status"]), (0, 1, "diagnostic", "passed"))
            self.assertEqual(report["records"][0]["case_config"]["count"], 80000)
            self.assertEqual(report["records"][0]["case_config"]["size"], 1024)
            self.assertEqual(report["case_timeout_seconds"], 3600)
            self.assertEqual(report["summary"], {})
            self.assertFalse(report["complete"])
        for shard, case, mode, revision in (("guests", "", "first-sync", "candidate"),
                ("idle-b", "generated-sdk", "acceptance", "baseline"),
                ("objects", "objects-cold", "first-sync", "candidate"),
                ("idle-b", "", "first-sync", "candidate")):
            with self.assertRaises(ValueError):
                execution_scope(shard, case, mode, revision)

    def test_instrumented_scope_retains_corpus_and_incomplete_attribution(self):
        scope = ("idle-b", "generated-sdk", "first-sync", "instrumented-candidate")
        self.assertEqual(execution_records(*scope), [("generated-sdk", 0, "instrumented-candidate")])
        self.assertTrue(execution_metadata(*scope)["instrumented"])
        with self.assertRaises(ValueError):
            execution_scope(scope[0], scope[1], "acceptance", scope[3])
        detail = {"samples": [{"wall_ns": 10}], "oracle_status": "passed",
                  "batch_attribution": {"status": "incomplete", "reasons": ["terminal evidence missing"]}}
        code, report, count, _ = self.child_fixture([detail], case_name=scope[1], mode=scope[2], revision=scope[3])
        row = report["records"][0]
        self.assertEqual((code, count, row["status"]), (1, 1, "incomplete"))
        self.assertEqual(row["binary"], "firemage-mount-bench-faults")
        self.assertEqual(row["binary_sha256"], "a"*64)
        self.assertEqual(row["result"]["oracle_status"], "passed")
        self.assertEqual(row["case_config"]["count"], 80000)
        self.assertEqual(report["summary"], {})

    def test_batch_process_admission_freshness_and_reconnect_preserve_cumulative_evidence(self):
        batch = BatchTiming("protocol")
        batch.accept(batch_packet())
        batch.accept(batch_packet(22, "endpoint"))
        self.assertEqual(batch.live()["processes"], [])
        batch.bind(batch_owners(), 11)
        batch.wait_initial(0)
        batch.accept(batch_packet(sequence=2, stamp=110))
        batch.accept(batch_packet(22, "endpoint", sequence=2, stamp=110, active=1))
        batch.accept(batch_packet(22, "endpoint", sequence=4, stamp=120, finished=1, dropped=1))
        first = batch.checkpoint("1", 105, 0)
        self.assertEqual(first, 0)
        evidence = batch.evidence()
        self.assertEqual(evidence["status"], "complete")
        self.assertEqual(sum(stream["final"]["snapshot"]["file_flushes"]["calls"] for stream in evidence["instances"].values()), 1)
        batch.rebind()
        batch.accept(batch_packet(33, "endpoint", stamp=130))
        batch.bind(batch_owners(33), 11)
        batch.accept(batch_packet(22, "endpoint", sequence=5, stamp=135, finished=1, dropped=1))
        batch.accept(batch_packet(sequence=3, stamp=150))
        batch.accept(batch_packet(33, "endpoint", sequence=2, stamp=150, finished=1))
        batch.checkpoint("2", 140, 0)
        final = batch.evidence()
        validate_batch_evidence(final, "protocol", require_complete=True)
        self.assertEqual(final["checkpoints"][0], evidence["checkpoints"][0])
        self.assertEqual(sum(stream["final"]["snapshot"]["file_flushes"]["calls"] for stream in final["instances"].values()), 2)
        self.assertTrue(final["instances"][batch_packet(22, "endpoint")["instance"]]["retired"])

    def test_batch_terminal_must_follow_reply_and_failures_stay_sticky(self):
        batch = BatchTiming("local")
        batch.bind(batch_owners()[:1], 11)
        batch.accept(batch_packet())
        with mock.patch("metrics.progress") as live:
            batch.checkpoint("1", 101, 0)
        self.assertEqual(live.call_args.kwargs["batch_timing"]["status"], "incomplete")
        self.assertIn("post-reply", live.call_args.kwargs["batch_timing"]["reasons"][0])
        self.assertEqual(batch.evidence()["status"], "incomplete")
        batch.accept(batch_packet(sequence=2, stamp=102, finished=1))
        batch.checkpoint("2", 101, 0)
        self.assertEqual(batch.evidence()["status"], "incomplete")
        self.assertIn("post-reply", batch.evidence()["reasons"][0])
        with self.assertRaises(ValueError):
            validate_batch_evidence(batch.evidence(), "local", require_complete=True)

    def test_batch_schema_identity_saturation_and_retention_bounds(self):
        packet = batch_packet()
        for changed in (dict(packet, sequence=True), dict(packet, snapshot_start_ns=-1),
                        dict(packet, attachment=0), dict(packet, instance="not-a-uuid")):
            with self.assertRaises(ValueError):
                validate_batch_observation(changed)
        changed = copy.deepcopy(packet)
        changed["snapshot"]["declared_batch_sizes"].pop()
        with self.assertRaises(ValueError):
            validate_batch_observation(changed)
        batch = BatchTiming("local")
        batch.bind(batch_owners()[:1], 11)
        batch.accept(packet)
        for changed in (dict(packet, sequence=2, pid=12), dict(packet, sequence=2, proc_starttime=999),
                        dict(packet, sequence=2, instance=batch_packet(33)["instance"])):
            with self.assertRaises(ValueError):
                batch.accept(changed)
        saturated = batch_packet(sequence=2, stamp=110)
        saturated["snapshot"]["saturated"] = True
        batch.accept(saturated)
        self.assertIn("saturation", batch.evidence()["reasons"][0])
        limited = BatchTiming("local")
        limited.bind(batch_owners()[:1], 11)
        limited.retained_bytes = 2*1024*1024
        limited.accept(packet)
        self.assertFalse(limited.streams)
        self.assertIn("retention", limited.evidence()["reasons"][0])

    def test_batch_datagrams_share_activity_channel_without_request_identity(self):
        from metrics import ActivityReceiver
        receiver = ActivityReceiver("local")
        self.addCleanup(receiver.close)
        receiver.batch.bind(batch_owners()[:1], 11)
        receiver.begin("active-request", 0)
        receiver.accept(json.dumps(batch_packet()).encode())
        self.assertIsNone(receiver.snapshot()["latest"])
        self.assertEqual(len(receiver.batch.streams), 1)
        with self.assertRaises(ValueError):
            receiver.accept(json.dumps(batch_packet()).encode(), socket.MSG_TRUNC)

    def test_lane_histogram_versions_and_process_schema_are_explicit(self):
        old = batch_packet(finished=3)
        validate_batch_observation(old)
        current = copy.deepcopy(old)
        current["snapshot"].update(schema=2, admitted_lanes=[0, 0, 1, 2])
        current["snapshot"]["admissions"].update(concurrent=2, spawn_failed=1)
        validate_batch_observation(current)
        for lanes in ([0]*3, [0]*5, [0, 0, 0, True], [0, 0, 0, -1], [0, 0, 0, 2]):
            invalid = copy.deepcopy(current)
            invalid["snapshot"]["admitted_lanes"] = lanes
            with self.assertRaises(ValueError):
                validate_batch_observation(invalid)
        invalid = copy.deepcopy(current)
        invalid["snapshot"]["schema"] = 1
        with self.assertRaises(ValueError):
            validate_batch_observation(invalid)
        batch = BatchTiming("local")
        batch.bind(batch_owners()[:1], 11)
        initial = batch_packet()
        initial["snapshot"].update(schema=2, admitted_lanes=[0]*4)
        batch.accept(initial)
        current.update(sequence=2, snapshot_start_ns=110)
        batch.accept(current)
        batch.checkpoint("1", 105, 0)
        evidence = batch.evidence()
        validate_batch_evidence(evidence, "local", require_complete=True)
        old.update(sequence=3, snapshot_start_ns=120)
        with self.assertRaisesRegex(ValueError, "schema changed"):
            batch.accept(old)
        evidence["instances"][initial["instance"]]["latest"] = old
        with self.assertRaises(ValueError):
            validate_batch_evidence(evidence, "local", require_complete=True)

    def test_instrumented_reply_clock_excludes_observer_wait_and_preserves_reply_on_expiry(self):
        session = Session.__new__(Session)
        session.sequence, session.process = 0, SimpleNamespace(stdin=mock.Mock())
        session.activity, session.batch = mock.Mock(), mock.Mock()
        clock = [1000]
        def line(_):
            clock[0] += 100
            return {"id": str(session.sequence), "ok": True, "result": {"ok": True, "live_activity": {}}}
        def finish(*_):
            clock[0] += 10
            return {}
        def checkpoint(*_):
            clock[0] += 200
            return 0
        session._line = line
        session.activity.finish.side_effect = finish
        session.batch.checkpoint.side_effect = checkpoint
        with mock.patch("session.time.monotonic_ns", side_effect=lambda: clock[0]), \
                mock.patch("session.time.monotonic", side_effect=lambda: clock[0]/1e9):
            reply = session.request("sync", timeout=1)["result"]
        self.assertEqual((reply["request_wall_ns"], reply["observer_wait_ns"]), (100, 210))
        self.assertEqual(session.batch.checkpoint.call_args.args[:2], ("1", 1100))
        session.batch.checkpoint.side_effect = TimeoutError("case expired during observer wait")
        with mock.patch("session.time.monotonic_ns", side_effect=lambda: clock[0]), \
                mock.patch("session.time.monotonic", side_effect=lambda: clock[0]/1e9), \
                self.assertRaises(TimeoutError) as failure:
            session.request("sync", timeout=1)
        self.assertTrue(failure.exception.batch_sync_reply["ok"])
        self.assertEqual(failure.exception.batch_sync_reply["request_wall_ns"], 100)

    @mock.patch("session.Sampler", FakeSampler)
    def test_instrumented_observer_failure_cannot_turn_reply_into_success(self):
        session = self.fake_session([])
        session.batch = mock.Mock()
        error = TimeoutError("observer deadline")
        error.batch_sync_reply = {"ok": True, "request_wall_ns": 100, "observer_wait_ns": 20}
        session.request = mock.Mock(side_effect=error)
        with self.assertRaises(SyncFailure) as failure:
            session.measured(timeout_ms=1000)
        self.assertTrue(failure.exception.sample["probe"]["ok"])
        self.assertIn("observer deadline", failure.exception.sample["controller_error"])

    def test_instrumented_failure_diagnostics_keep_attribution_after_cleanup(self):
        attribution = {"schema": BATCH_SCHEMA, "status": "incomplete", "reasons": ["stale terminal"]}
        original = RuntimeError("cleanup failed")
        with self.assertRaises(RuntimeError) as caught, retain_diagnostics({"initial_sync_wall_ns": 10, "batch_attribution": attribution}):
            raise original
        self.assertIs(caught.exception, original)
        self.assertEqual(caught.exception.benchmark_attribution, attribution)
        self.assertEqual(caught.exception.benchmark_diagnostics["initial_sync_wall_ns"], 10)

    def test_diagnostic_remaining_budget_reaches_sync_and_measured_deadline(self):
        session = SimpleNamespace(deadline=4000, measured=mock.Mock(return_value={}))
        with mock.patch("session.time.monotonic", return_value=500):
            scenarios.observed_sync(session)
        self.assertEqual(session.measured.call_args.kwargs["timeout_ms"], 3500000)
        session = self.fake_session([{"ok": True}])
        session.deadline = 25
        with mock.patch("session.Sampler", FakeSampler), mock.patch("session.time.monotonic", return_value=20):
            session.measured(timeout_ms=3600000)
        self.assertEqual(session.calls[0][1]["timeout_ms"], 5000)
        self.assertEqual(session.calls[0][1]["timeout"], 5)

    def test_activity_datagrams_validate_identity_metrics_rate_and_terminal_drain(self):
        from metrics import ActivityReceiver, COUNTERS
        receiver = ActivityReceiver()
        self.addCleanup(receiver.close)
        receiver.begin("1", 0)
        activity = dict.fromkeys(COUNTERS, 0)
        activity.update(phase="applying", operations_total=1000)
        packet = dict(schema=1, type="activity", request_id="1", attachment=0,
                      sequence=1, elapsed_ns=0, activity=activity)
        with mock.patch("metrics.time.monotonic_ns", side_effect=[0, 31_000_000_000]):
            receiver.accept(json.dumps(packet).encode())
            packet.update(sequence=3, elapsed_ns=31_000_000_000)
            packet["activity"]["operations_completed"] = 310
            receiver.accept(json.dumps(packet).encode())
        estimate = receiver.snapshot()["latest"]["estimate"]
        self.assertEqual(estimate["operations_per_second"], 10)
        self.assertEqual(estimate["remaining_pass_seconds"], 69)
        health = receiver.finish(dict(observations=3, sent=2, dropped=1, error=None))
        self.assertTrue(health["health"]["drain_complete"])
        incomplete = receiver.finish(dict(observations=4, sent=3, dropped=1, error=None), timeout=0)
        self.assertFalse(incomplete["health"]["drain_complete"])
        for change in ({"request_id": "old"}, {"sequence": 3},
                       {"activity": dict(activity, bytes_staged=-1)},
                       {"activity": dict(activity, phase="invented")},
                       {"activity": dict(activity, metrics={"phase_ns": {"applying": True}})}):
            with self.assertRaises(ValueError):
                receiver.accept(json.dumps({**packet, "sequence": 4, **change}).encode())
        with self.assertRaises(ValueError):
            receiver.accept(json.dumps(dict(packet, sequence=4)).encode(), socket.MSG_TRUNC)
        receiver.begin("2", 0)
        with self.assertRaises(ValueError):
            receiver.accept(json.dumps(dict(packet, sequence=4)).encode())
        self.assertIsNone(receiver.snapshot()["latest"])

    def test_probe_start_failure_closes_activity_without_starting_receiver(self):
        with tempfile.TemporaryDirectory() as temporary, mock.patch("session.ActivityReceiver") as receiver, \
                mock.patch("session.os.geteuid", return_value=1000), \
                mock.patch("session.subprocess.Popen", side_effect=OSError("spawn failed")):
            receiver.return_value.sender.fileno.return_value = 5
            with self.assertRaisesRegex(OSError, "spawn failed"):
                Session("unused", {"root": temporary}, Path(temporary)/"log", live_activity=True)
            receiver.return_value.start.assert_not_called()
            receiver.return_value.close.assert_called_once()

    def test_installation_eta_retains_alternating_phases_and_resets_changed_work(self):
        from metrics import ActivityReceiver, COUNTERS
        receiver = ActivityReceiver()
        self.addCleanup(receiver.close)
        receiver.begin("1", 0)
        sequence, clock = [0], [0]
        def observe(second, phase, completed, total=1000, request="1", attachment=0):
            sequence[0] += 1
            clock[0] = second * 1_000_000_000
            activity = dict.fromkeys(COUNTERS, 0)
            activity.update(phase=phase, operations_completed=completed, operations_total=total, metrics={})
            packet = dict(schema=1, type="activity", request_id=request, attachment=attachment,
                          sequence=sequence[0], elapsed_ns=clock[0], activity=activity)
            receiver.accept(json.dumps(packet).encode())
            return receiver.snapshot()["latest"]["estimate"]
        with mock.patch("metrics.time.monotonic_ns", side_effect=lambda: clock[0]):
            observe(0, "applying", 0)
            observe(10, "staging", 100)
            observe(20, "applying", 200)
            estimate = observe(31, "staging", 310)
            self.assertEqual(estimate["operations_per_second"], 10)
            self.assertEqual(estimate["remaining_pass_seconds"], 69)
            self.assertIn("installation", estimate["scope"])
            self.assertIsNone(observe(32, "committing", 320)["remaining_pass_seconds"])
            self.assertFalse(receiver.window)
            observe(33, "applying", 330)
            self.assertEqual(observe(64, "staging", 640)["operations_per_second"], 10)
            self.assertIsNone(observe(65, "applying", 650, total=1100)["remaining_pass_seconds"])
            self.assertEqual(observe(96, "staging", 960, total=1100)["operations_per_second"], 10)
            self.assertIsNone(observe(97, "applying", 1, total=1100)["remaining_pass_seconds"])
            receiver.begin("2", 0)
            self.assertIsNone(observe(128, "staging", 2, total=1100, request="2")["remaining_pass_seconds"])
            receiver.begin("2", 1)
            self.assertIsNone(observe(159, "applying", 3, total=1100, request="2", attachment=1)["remaining_pass_seconds"])

    @mock.patch("session.Sampler", FakeSampler)
    def test_interrupted_request_retains_its_last_live_activity(self):
        session = self.fake_session([])
        session.request = mock.Mock(side_effect=TimeoutError("outer deadline"))
        session.activity = mock.Mock()
        session.activity.snapshot.return_value = dict(latest={"sequence": 7}, health=None)
        with self.assertRaises(SyncFailure) as failure:
            session.measured(timeout_ms=1000)
        self.assertEqual(failure.exception.sample["activity_observation"]["latest"]["sequence"], 7)

    def test_completed_first_call_is_retained_before_oracle_failure(self):
        session, partial = TimedSession([10]), {}
        with mock.patch("scenarios.time.monotonic_ns", side_effect=lambda: session.now), \
                mock.patch("scenarios.converge", side_effect=TimeoutError("oracle deadline")), \
                self.assertRaisesRegex(TimeoutError, "oracle deadline"):
            scenarios.sync_converged(session, {}, None, [], {}, [], on_initial=partial.update)
        self.assertEqual(partial, {"initial_sync_wall_ns": 10})

    def test_first_sync_stops_after_initial_oracle_and_keeps_completed_timing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            session = self.fake_session([])
            session.hello, session.require, session.close = {}, mock.Mock(), mock.Mock()
            result = dict(initial_sync_wall_ns=10,
                          initial_convergence=dict(sync_wall_ns=10, oracle_wall_ns=2, total_wall_ns=12, sample_indices=[0]))
            with mock.patch("scenarios.Session", return_value=session), \
                    mock.patch("scenarios.sync_converged", return_value=result) as sync, \
                    mock.patch("scenarios.idle") as idle, mock.patch("scenarios.validate_reopened") as reopen:
                actual = scenarios.run_case("unused", Case("small-sdk", "idle", count=2, size=4, variant="sdk"),
                                            root, root/"log", first_sync=True, deadline=999)
            self.assertEqual(actual["initial_convergence"], result["initial_convergence"])
            sync.assert_called_once()
            idle.assert_not_called()
            reopen.assert_not_called()

    def test_real_signals_distinguish_case_timeout_from_sticky_stop(self):
        script = '''
import os, signal
from contract import StopRequested, cleanup_phase, ensure_running, interrupted, stop_signal
for number in (signal.SIGALRM, signal.SIGTERM, signal.SIGINT):
    signal.signal(number, interrupted)
os.kill(os.getpid(), signal.SIGALRM)
'''
        alarm = subprocess.run([sys.executable, "-B", "-c", script], capture_output=True,
                               cwd=Path(__file__).parent, timeout=5)
        self.assertNotEqual(alarm.returncode, 0)
        self.assertIn(b"TimeoutError: benchmark case alarm expired", alarm.stderr)
        for number in (signal.SIGTERM, signal.SIGINT):
            stopped = subprocess.run([sys.executable, "-B", "-c", script.rsplit("os.kill", 1)[0] + f'''
with cleanup_phase():
    os.kill(os.getpid(), {number})
    os.kill(os.getpid(), {number})
    assert stop_signal() == {number}
try:
    ensure_running()
except StopRequested as error:
    assert error.signal == {number}
else:
    raise AssertionError("stop was swallowed")
'''], capture_output=True, cwd=Path(__file__).parent, timeout=5)
            self.assertEqual(stopped.returncode, 0, stopped.stderr)

    @mock.patch("session.Sampler", FakeSampler)
    def test_stop_retains_passes_and_escapes_measured_even_with_allow_error(self):
        for allow_error in (False, True):
            with self.subTest(allow_error=allow_error), mock.patch.object(contract, "_stop_signal", None):
                first = {"ok": False, "interruption": "budget-exhausted"}
                session = self.fake_session([first])
                session.close = mock.Mock()
                original = session.request
                count = 0
                def request(command, **arguments):
                    nonlocal count
                    count += 1
                    if count == 1 and not allow_error:
                        return original(command, **arguments)
                    contract.interrupted(signal.SIGTERM, None)
                session.request = request
                with self.assertRaises(StopRequested) as failure, session:
                    session.measured(attachment=0, timeout_ms=1000, allow_error=allow_error)
                sample = failure.exception.sample
                self.assertEqual(failure.exception.benchmark_samples, [sample])
                self.assertEqual(sample["processes"], {"scope": "test"})
                self.assertEqual(sample["resumed_passes"], [] if allow_error else [first])
                self.assertFalse(sample["probe"]["ok"])
                self.assertEqual(sample["reconnects"], [])
                self.assertEqual(count, 1 if allow_error else 2)
                session.close.assert_called_once()

    def test_stop_during_sampler_cleanup_keeps_evidence_and_blocks_a_new_session(self):
        session = self.fake_session([{"ok": True}])
        def finish():
            contract.interrupted(signal.SIGINT, None)
            return {"scope": "test"}
        with mock.patch("session.Sampler") as sampler:
            sampler.return_value.finish.side_effect = finish
            with self.assertRaises(StopRequested) as failure:
                session.measured(attachment=0, timeout_ms=1000, allow_error=True)
            sampler.return_value.finish.assert_called_once()
        self.assertEqual(failure.exception.sample, session.samples[0])
        with self.assertRaises(StopRequested):
            Session(None, {}, None)

    def test_alarm_during_sampler_cleanup_preserves_evidence_and_cleanup_errors(self):
        session = self.fake_session([{"ok": True}])
        def finish():
            contract.interrupted(signal.SIGALRM, None)
            return {"scope": "test"}
        with mock.patch("session.Sampler") as sampler:
            sampler.return_value.finish.side_effect = finish
            with self.assertRaises(TimeoutError) as failure:
                session.measured(attachment=0, timeout_ms=1000, allow_error=True)
            sampler.return_value.finish.assert_called_once()
        self.assertEqual(failure.exception.sample, session.samples[0])
        self.assertEqual(failure.exception.sample["processes"], {"scope": "test"})
        with self.assertRaisesRegex(RuntimeError, "cleanup failed"):
            with contract.cleanup_phase():
                raise RuntimeError("cleanup failed")
        with self.assertRaises(TimeoutError):
            Session(None, {}, None)
        failed = self.fake_session([])
        failed.closed = False
        failed.process = mock.Mock()
        with mock.patch("session.stop_group", side_effect=RuntimeError("cleanup failed")) as cleanup:
            with self.assertRaisesRegex(RuntimeError, "cleanup failed") as failure, failed:
                failed.close()
            cleanup.assert_called_once_with(failed.process)
        self.assertEqual(failure.exception.benchmark_samples, [])
        self.assertTrue(contract.is_case_expired())

    def child_fixture(self, action, *, guests=False, process=None, case_cleanup=None, report_hook=None, case_name="", mode="acceptance", revision="candidate"):
        import run
        with tempfile.TemporaryDirectory() as temporary, contextlib.ExitStack() as patches:
            parent = Path(temporary)
            results = parent / "results"
            results.mkdir()
            scratch = parent / "scratch"
            scratch.mkdir()
            cases = full_matrix() if case_name else [Case("fixture-case", "bulk", pairs=1)]
            case = next(item for item in cases if not case_name or item.name == case_name)
            shard = next(name for name, values in shard_inventory().items() if case_name in values) if case_name else "fixture"
            args = SimpleNamespace(bundle=parent, shard="guests" if guests else shard, case=case_name,
                results=results, fixtures=parent, parent_netns="outer", mode=mode, revision=revision)
            manifest = {"resources": {"cpu_count": 4, "memory_mb": 8192}, "workload_profile": "full-v1",
                        "files": {"firemage-mount-bench-faults": {"sha256": "a"*64, "size": 1}}}
            expected = [] if guests else [(case.name, 0, revision) for revision in ("baseline", "candidate")]
            if case_name:
                expected = execution_records(shard, case_name, mode, revision)
            metadata = execution_metadata(shard, case_name, mode, revision) if case_name else {
                "required_cases": list(GUEST_CASES) if guests else [case.name],
                "required_guest_cases": list(GUEST_CASES) if guests else [], "expected_records": expected}
            read_text = Path.read_text
            replacements = {"os.readlink": "private", "os.cpu_count": 4, "subprocess.run": None,
                "resource.setrlimit": None, "validate_identity": None, "prerequisites": {},
                "executable_preflight": {}, "digest": "fixture", "tempfile.mkdtemp": str(scratch),
                "LiveProgress": mock.Mock(),
                "full_matrix": cases, "execution_metadata": metadata, "execution_scope": None,
                "execution_records": expected, "signal.alarm": None}
            for name, value in replacements.items():
                patches.enter_context(mock.patch("run." + name, return_value=value))
            patches.enter_context(mock.patch.object(Path, "read_text", lambda path, *a, **kw:
                "MemTotal: 8000000 kB\n" if str(path) == "/proc/meminfo" else read_text(path, *a, **kw)))
            launches = patches.enter_context(mock.patch.object(run, "run_case", side_effect=action))
            cleanup = patches.enter_context(mock.patch.object(run, "stop_group"))
            if case_cleanup is not None:
                patches.enter_context(mock.patch.object(run, "remove_owned", side_effect=case_cleanup))
            if report_hook is not None:
                write = run.atomic_json
                def write_report(path, value):
                    write(path, value)
                    report_hook(value)
                patches.enter_context(mock.patch.object(run, "atomic_json", side_effect=write_report))
            if process is not None:
                patches.enter_context(mock.patch.object(run.subprocess, "Popen", return_value=process))
            try:
                code = run.child(args, manifest)
            except StopRequested:
                code = 1
            return code, json.loads((results / "performance.json").read_text()), launches.call_count, cleanup

    def test_case_alarm_continues_but_stop_and_replaced_stop_end_the_matrix(self):
        for number, replaced in ((signal.SIGALRM, False), (signal.SIGTERM, False),
                                 (signal.SIGINT, False), (signal.SIGTERM, True)):
            with self.subTest(number=number, replaced=replaced), mock.patch.object(contract, "_stop_signal", None):
                calls = 0
                def action(*_):
                    nonlocal calls
                    calls += 1
                    if calls == 1:
                        try:
                            contract.interrupted(number, None)
                        finally:
                            if replaced:
                                raise RuntimeError("cleanup replaced stop")
                    return {"samples": [{"wall_ns": 1}]}
                code, report, count, _ = self.child_fixture(action)
                self.assertEqual(code, 1)
                self.assertEqual(report["status"], "failed")
                self.assertEqual(len(report["expected_records"]), 2)
                self.assertEqual(count, 2 if number == signal.SIGALRM else 1)
                self.assertEqual(len(report["records"]), count)
                self.assertEqual(report["records"][0]["status"], "failed")
                if number != signal.SIGALRM:
                    self.assertEqual(report["stop_signal"], number)
                    self.assertEqual(report["summary"], {})

    def test_expiring_peer_or_case_cleanup_fails_that_row_before_next_case(self):
        for boundary in ("peer", "case"):
            with self.subTest(boundary=boundary):
                calls, cleaned, after_peer = [], [], []
                session = Session.__new__(Session)
                session.closed = False
                session.process = mock.Mock()
                session.process.poll.return_value = None
                session.log_thread, session.log = mock.Mock(), mock.Mock()
                session.request = mock.Mock(side_effect=lambda *a, **kw:
                    contract.interrupted(signal.SIGALRM, None))
                def action(*_):
                    calls.append(True)
                    if len(calls) == 1 and boundary == "peer":
                        session.close()
                        after_peer.append(True)
                    return {"samples": [{"wall_ns": 1}]}
                def case_cleanup(root, parent):
                    cleaned.append(True)
                    if len(cleaned) == 1:
                        contract.interrupted(signal.SIGALRM, None)
                    remove_owned(root, parent)
                with mock.patch("session.stop_group") as stopped:
                    code, report, count, _ = self.child_fixture(action,
                        case_cleanup=case_cleanup if boundary == "case" else None)
                self.assertEqual(code, 1)
                self.assertEqual(count, 2)
                self.assertEqual([row["status"] for row in report["records"]], ["failed", "passed"])
                self.assertTrue(report["records"][0]["case_timeout"])
                self.assertFalse(contract.is_case_expired())
                self.assertEqual(after_peer, [])
                if boundary == "peer":
                    stopped.assert_called_once_with(session.process)
                    session.log.close.assert_called_once()

    def test_signal_during_case_report_rewrites_pass_before_boundary_reset(self):
        for number in (signal.SIGALRM, signal.SIGTERM):
            with self.subTest(number=number), mock.patch.object(contract, "_stop_signal", None):
                fired = False
                def report_hook(report):
                    nonlocal fired
                    if not fired and report["records"]:
                        fired = True
                        contract.interrupted(number, None)
                code, report, count, _ = self.child_fixture(
                    lambda *_: {"samples": [{"wall_ns": 1}]}, report_hook=report_hook)
                self.assertEqual(code, 1)
                self.assertEqual(report["status"], "failed")
                self.assertEqual(report["records"][0]["status"], "failed")
                self.assertNotIn("baseline", report["summary"].get("fixture-case", {}))
                self.assertEqual(count, 2 if number == signal.SIGALRM else 1)
                self.assertFalse(contract.is_case_expired())
                self.assertEqual(contract.stop_signal(), None if number == signal.SIGALRM else number)

    def test_guest_and_session_groups_are_cleaned_when_wait_or_shutdown_stops(self):
        process = mock.Mock()
        process.wait.side_effect = lambda **_: contract.interrupted(signal.SIGTERM, None)
        code, report, _, cleanup = self.child_fixture(None, guests=True, process=process)
        self.assertEqual(code, 1)
        self.assertEqual(report["status"], "failed")
        self.assertEqual(report["required_guest_cases"], list(GUEST_CASES))
        cleanup.assert_called_once_with(process)
        session = Session.__new__(Session)
        session.closed = False
        session.process = mock.Mock()
        session.process.poll.return_value = None
        session.request = mock.Mock(side_effect=StopRequested(signal.SIGINT))
        with mock.patch("session.stop_group") as cleanup, self.assertRaises(StopRequested):
            session.close()
        cleanup.assert_called_once_with(session.process)

    def test_group_cleanup_allows_child_grace_after_wrapper_exits(self):
        script = '''
import ctypes, os, signal, subprocess, sys, tempfile, time
from pathlib import Path
from contract import group_members, stop_group
assert ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) == 0
with tempfile.TemporaryDirectory() as directory:
    marker = Path(directory) / "cleaned"
    for graceful in (True, False):
        child = """
import os, signal, sys, time
if os.fork() == 0:
    def stop(*_):
        if sys.argv[2] == 'True':
            time.sleep(.15)
            open(sys.argv[1], 'w').close()
            os._exit(0)
    signal.signal(signal.SIGTERM, stop)
    print('ready', flush=True)
else:
    signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
while True:
    time.sleep(1)
"""
        process = subprocess.Popen([sys.executable, '-c', child, str(marker), str(graceful)],
            stdout=subprocess.PIPE, start_new_session=True)
        try:
            assert process.stdout.readline() == b'ready\\n'
            started = time.monotonic()
            stop_group(process, timeout=.5)
            assert time.monotonic() - started < 1.5
            assert marker.exists() == graceful
            assert group_members(process.pid) == []
            marker.unlink(missing_ok=True)
        finally:
            stop_group(process, timeout=.5)
            process.stdout.close()
'''
        result = subprocess.run([sys.executable, "-B", "-c", script], capture_output=True,
                                cwd=Path(__file__).parent, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_real_alarm_during_group_cleanup_defers_until_kill_and_reap(self):
        script = '''
import signal, subprocess, sys, time
from contract import group_members, interrupted, is_case_expired, reset_case_expiry, stop_group
signal.signal(signal.SIGALRM, interrupted)
child = "import signal,time; signal.signal(signal.SIGTERM, signal.SIG_IGN); print('ready',flush=True); time.sleep(10)"
process = subprocess.Popen([sys.executable, '-c', child], stdout=subprocess.PIPE, start_new_session=True)
try:
    assert process.stdout.readline() == b'ready\\n'
    started = time.monotonic()
    signal.setitimer(signal.ITIMER_REAL, .05)
    try:
        stop_group(process, timeout=.2)
    except TimeoutError:
        assert is_case_expired()
        assert process.poll() == -signal.SIGKILL
        assert group_members(process.pid) == []
        assert time.monotonic() - started < 1
    else:
        raise AssertionError('expired alarm did not escape completed cleanup')
finally:
    signal.setitimer(signal.ITIMER_REAL, 0)
    reset_case_expiry()
    stop_group(process, timeout=.2)
    process.stdout.close()
'''
        result = subprocess.run([sys.executable, "-B", "-c", script], capture_output=True,
                                cwd=Path(__file__).parent, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)

    def bundle_fixture(self, parent):
        bundle = parent / "private" / "bundle"
        (bundle / "scripts" / "bench").mkdir(parents=True)
        bundle.parent.chmod(0o700)
        files = {}
        for name in [*BINARIES, *[f"scripts/bench/{name}.py" for name in SCRIPTS]]:
            path = bundle / name
            if name.startswith("firemage-mount-bench"):
                path.write_text("#!/bin/sh\necho 'mount benchmark: usage: firemage-mount-bench --session CONFIG' >&2\nexit 1\n")
            else:
                path.write_text("#!/bin/sh\nprintf 'fixture help\\n'\n")
            path.chmod(0o755 if name in BINARIES else 0o644)
            files[name] = {"size": path.stat().st_size, "sha256": digest(path)}
        manifest = {"schema": 1, "baseline": BASELINE, "files": files}
        (bundle / "benchmark.json").write_text(json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n")
        return bundle, bundle_manifest(bundle)

    def test_staging_preserves_verified_inventory_without_changing_private_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, manifest = self.bundle_fixture(parent)
            with staged_bundle(source, manifest, parent) as bundle:
                self.assertEqual(bundle_manifest(bundle), manifest)
                self.assertEqual(digest(source / "benchmark.json"), digest(bundle / "benchmark.json"))
                self.assertEqual(bundle.parent.stat().st_mode & 0o777, 0o711)
                for name in manifest["files"]:
                    copied = bundle / name
                    self.assertEqual(copied.stat().st_uid, os.geteuid())
                    self.assertNotEqual(copied.stat().st_ino, (source / name).stat().st_ino)
                    self.assertEqual(copied.stat().st_mode & 0o777, 0o555 if name in BINARIES else 0o444)
                self.assertEqual(set(executable_preflight(bundle, None)), set(BINARIES))
                staged_root = bundle.parent
            self.assertFalse(staged_root.exists())
            self.assertEqual(source.parent.stat().st_mode & 0o777, 0o700)

    def test_staging_rejects_changed_manifest_symlinks_and_oversized_artifacts(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, manifest = self.bundle_fixture(parent)
            changed = dict(manifest, unexpected=True)
            with self.assertRaises(ValueError), staged_bundle(source, changed, parent):
                self.fail("changed manifest reached execution")
            binary = source / BINARIES[0]
            binary.unlink()
            binary.symlink_to(source / BINARIES[1])
            with self.assertRaises(ValueError), staged_bundle(source, manifest, parent):
                self.fail("symlink reached execution")
            manifest["files"][BINARIES[0]]["size"] = 512 * 1024 * 1024 + 1
            (source / "benchmark.json").write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, "size bound"):
                bundle_manifest(source)
            self.assertEqual(list(parent.glob("fm-bench-bundle-*")), [])

    def test_preflight_stops_at_first_failed_executable_and_cleans_stage(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, manifest = self.bundle_fixture(parent)
            with mock.patch("contract.subprocess.Popen", wraps=__import__("subprocess").Popen) as launches:
                with self.assertRaisesRegex(RuntimeError, "preflight failed"):
                    with staged_bundle(source, manifest, parent) as bundle:
                        first = bundle / BINARIES[0]
                        first.chmod(0o755)
                        first.write_text("#!/bin/sh\nexit 9\n")
                        executable_preflight(bundle, None)
            self.assertEqual(launches.call_count, 1)
            self.assertEqual(list(parent.glob("fm-bench-bundle-*")), [])

    def test_failed_namespace_cleanup_retains_stage_and_fails_existing_report(self):
        import run
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, manifest = self.bundle_fixture(parent)
            results = parent / "results"
            results.mkdir()
            report = results / "performance.json"
            report.write_text(json.dumps({"status": "passed", "records": []}))
            args = SimpleNamespace(bundle=source, inside=False, shard="bulk-local-large", case="",
                                   results=results, fixtures=parent)
            process = mock.Mock()
            process.wait.return_value = 0
            staging = lambda source, manifest: staged_bundle(source, manifest, parent)
            with mock.patch.object(run, "arguments", return_value=args), \
                 mock.patch.object(run.signal, "signal"), \
                 mock.patch.object(run, "staged_bundle", side_effect=staging), \
                 mock.patch.object(run.subprocess, "Popen", return_value=process), \
                 mock.patch.object(run, "stop_group", side_effect=RuntimeError("owned process remains")):
                self.assertEqual(run.main(), 1)
            self.assertEqual(json.loads(report.read_text())["status"], "failed")
            retained = list(parent.glob("fm-bench-bundle-*"))
            self.assertEqual(len(retained), 1)
            remove_owned(retained[0], parent)

    def fake_session(self, outcomes):
        session = Session.__new__(Session)
        session.root = Path("/unused-fixture")
        session.config = {"mode": "protocol"}
        session.pids = lambda: []
        session.calls = []
        session.samples = []
        responses = iter(outcomes)
        def request(command, **arguments):
            session.calls.append((command, arguments))
            return {"ok": True, "result": next(responses)}
        session.request = request
        return session

    def test_convergence_sums_followups_without_oracle_or_reopen_time(self):
        session, samples = TimedSession([10, 20, 40]), []
        expected = {"correct": True}
        class TimedSnapshot(dict):
            def __eq__(self, other):
                session.now += 3
                return super().__eq__(other)
        def snapshot(path, **_):
            session.now += 2
            return TimedSnapshot(expected if path == "source" or session.completed >= 2 else {})
        def verify(*_, **__):
            session.now += 2
            self.assertGreaterEqual(session.completed, 2)
        with mock.patch("scenarios.time.monotonic_ns", lambda: session.now), \
             mock.patch("scenarios.snapshot", side_effect=snapshot), \
             mock.patch("scenarios.verify", side_effect=verify):
            result = scenarios.sync_converged(session, expected, "source", ["guest"], {}, samples)
            reopened = scenarios.validate_reopened(session, samples, (0,),
                lambda: scenarios.verify_roots(expected, "source", ["guest"], {}))
        self.assertEqual(result["initial_sync_wall_ns"], 10)
        self.assertEqual(result["initial_convergence"], {"sync_wall_ns": 30, "oracle_wall_ns": 24,
            "total_wall_ns": 59, "sample_indices": [0, 1]})
        self.assertEqual(reopened, {"reopen_wall_ns": 7, "sync_wall_ns": 40,
            "oracle_wall_ns": 4, "sample_indices": [2]})
        self.assertIsNone(result["first_correct_visibility_ns"])
        detail = dict(result, timing_schema="convergence-v1", samples=samples, post_reopen_validation=reopened)
        record = {"case": "bulk", "family": "bulk", "revision": "candidate", "status": "passed", "result": detail}
        self.assertEqual(summarize([record])["bulk"]["candidate"]["median"], 30)

    def test_interactive_edits_retain_every_corrective_raw_sample(self):
        session, samples = TimedSession([10, 20] * 20), []
        def snapshot(path, **_):
            session.now += 2
            return {"correct": True} if path == "source" or session.completed % 2 == 0 else {}
        with mock.patch("scenarios.time.monotonic_ns", lambda: session.now), \
             mock.patch("scenarios.snapshot", side_effect=snapshot), \
             mock.patch("scenarios.verify"), mock.patch("scenarios.mutate") as mutate:
            result = scenarios.interactive(session, SimpleNamespace(direction="host-to-vm", variant="mode"),
                "source", ["guest"], {}, samples)
        self.assertEqual(mutate.call_count, 20)
        self.assertEqual(len(samples), 40)
        for index, edit in enumerate(result["interactive_samples"]):
            self.assertEqual(edit["initial_sync_wall_ns"], 10)
            self.assertEqual(edit["initial_convergence"]["sync_wall_ns"], 30)
            self.assertEqual(edit["initial_convergence"]["sample_indices"], [index * 2, index * 2 + 1])

    def test_visibility_uses_sync_origin_and_observes_corrective_pass(self):
        session, samples = TimedSession([10, 20]), []
        listening, correct, observed = threading.Event(), threading.Event(), threading.Event()
        origins = []
        def first_visible(_path, _sha, _size, _done, result, origin):
            origins.append(origin)
            listening.set()
            if not correct.wait(1):
                raise AssertionError("corrective pass did not publish sentinel")
            result["first_correct_visibility_ns"] = session.now - origin
            observed.set()
        def snapshot(path, **_):
            self.assertTrue(listening.wait(1))
            if session.completed == 2:
                correct.set()
                self.assertTrue(observed.wait(1))
            return {"correct": True} if path == "source" or session.completed == 2 else {}
        with mock.patch("scenarios.time.monotonic_ns", lambda: session.now), \
             mock.patch("oracle.first_visible", side_effect=first_visible), \
             mock.patch("scenarios.snapshot", side_effect=snapshot), mock.patch("scenarios.verify"):
            result = scenarios.sync_converged(session, {"correct": True}, "source", ["guest"], {},
                samples, ("guest/payload", "sha", 1))
        self.assertEqual(origins, [105])
        self.assertEqual(result["first_correct_visibility_ns"], 35)
        self.assertEqual(result["initial_convergence"]["sync_wall_ns"], 30)

    def test_visibility_hash_origin_and_unobserved_result(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "payload"
            path.write_bytes(b"correct")
            stopped, result = threading.Event(), {"first_correct_visibility_ns": None}
            stopped.set()
            with mock.patch("oracle.time.monotonic_ns", return_value=150):
                oracle.first_visible(path, digest(path), 7, stopped, result, 100)
            self.assertEqual(result["first_correct_visibility_ns"], 50)
            result = {"first_correct_visibility_ns": None}
            oracle.first_visible(path, "wrong-hash", 7, stopped, result, 100)
            self.assertIsNone(result["first_correct_visibility_ns"])

    def test_visibility_and_sampler_cleanup_on_start_failure_stop_or_alarm(self):
        for number in (None, signal.SIGTERM, signal.SIGALRM):
            with self.subTest(number=number), mock.patch.object(contract, "_stop_signal", None), \
                 mock.patch.object(contract, "_case_expired", False), \
                 mock.patch("session.Sampler") as sampler, mock.patch("oracle.first_visible") as observe:
                sampler.return_value.finish.return_value = {"scope": "test"}
                session = self.fake_session([])
                visibility = oracle.Visibility(("payload", "sha", 1))
                def fail(_origin):
                    if number is not None:
                        contract.interrupted(number, None)
                    raise RuntimeError("start callback failed")
                kind = RuntimeError if number is None else StopRequested if number == signal.SIGTERM else TimeoutError
                with self.assertRaises(kind) as failure, visibility:
                    session.measured(on_start=fail, allow_error=True)
                sampler.return_value.finish.assert_called_once()
                self.assertFalse(visibility.thread.is_alive())
                self.assertIsNone(visibility.origin)
                observe.assert_not_called()
                self.assertEqual(session.calls, [])
                self.assertEqual(session.samples, [failure.exception.sample])

    def test_measurement_publishes_origin_after_setup_and_before_request(self):
        session, events = self.fake_session([{"ok": True}]), []
        session.pids = lambda: events.append("status") or []
        request = session.request
        def sync(command, **arguments):
            events.append("sync")
            self.assertNotIn("on_start", arguments)
            return request(command, **arguments)
        session.request = sync
        def sampler(*_):
            events.append("sampler")
            return SimpleNamespace(finish=lambda: events.append("finished") or {})
        with mock.patch("session.Sampler", side_effect=sampler), \
             mock.patch("session.time.monotonic_ns", side_effect=[100, 140]):
            sample = session.measured(on_start=lambda origin: events.append(origin))
        self.assertEqual(events, ["status", "sampler", 100, "sync", "finished"])
        self.assertEqual(sample["wall_ns"], 40)

    def test_started_visibility_stops_before_propagating_cancellation(self):
        for number in (signal.SIGTERM, signal.SIGALRM):
            with self.subTest(number=number), mock.patch.object(contract, "_stop_signal", None), \
                 mock.patch.object(contract, "_case_expired", False):
                watching = threading.Event()
                def observe(_path, _sha, _size, done, _result, _origin):
                    watching.set()
                    if not done.wait(1):
                        raise AssertionError("observer did not receive stop")
                visibility = oracle.Visibility(("payload", "sha", 1))
                kind = StopRequested if number == signal.SIGTERM else TimeoutError
                with mock.patch("oracle.first_visible", side_effect=observe), \
                     self.assertRaises(kind), visibility:
                    visibility.start(100)
                    self.assertTrue(watching.wait(1))
                    contract.interrupted(number, None)
                self.assertFalse(visibility.thread.is_alive())

    def test_phase_summaries_keep_specialized_scopes_and_legacy_reports(self):
        samples = [{"wall_ns": value} for value in (100, 10, 20, 300)]
        samples[2]["tiny_operation_ns"] = 7
        phase = {"sync_wall_ns": 30, "oracle_wall_ns": 90, "total_wall_ns": 150, "sample_indices": [1, 2]}
        reopen = {"sync_wall_ns": 300, "oracle_wall_ns": 5, "reopen_wall_ns": 6, "sample_indices": [3]}
        detail = {"timing_schema": "convergence-v1", "initial_sync_wall_ns": 100,
            "samples": samples, "initial_convergence": phase, "post_reopen_validation": reopen,
            "recovery_convergence": phase, "conflict_convergence": phase,
            "idle_sample_indices": [1, 2], "warm_sample_indices": [1, 2],
            "interactive_samples": [{"initial_convergence": phase}]}
        for case, family, median in (("bulk", "bulk", 30), ("idle", "idle", 15),
            ("objects-warm", "objects", 15), ("sharing", "sharing", 7),
            ("edit", "interactive", 30), ("conflict", "conflict", 30),
            ("recovery", "recovery", 30), ("objects-revoke", "objects", 30)):
            record = {"case": case, "family": family, "status": "passed", "revision": "candidate", "result": detail}
            self.assertEqual(summarize([record])[case]["candidate"]["median"], median)
        bulk = dict(record, case="bulk", family="bulk")
        for change in ({"initial_convergence": {}}, {"timing_schema": "unknown"},
                       {"initial_convergence": dict(phase, sync_wall_ns=100)},
                       {"initial_convergence": dict(phase, sample_indices=[1, 1])}):
            with self.assertRaises((ValueError, KeyError)):
                summarize([dict(bulk, result=dict(detail, **change))])
        self.assertEqual(summarize([dict(bulk, status="failed", result={}),
            dict(bulk, revision="instrumented-candidate", result={})]), {})
        legacy = dict(bulk, result={"samples": samples})
        self.assertEqual(summarize([legacy])["bulk"]["candidate"]["median"], 100)

    def test_generated_directories_ignore_umask_without_changing_private_ancestors(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            parent.chmod(0o700)
            previous = os.umask(0o077)
            try:
                for kind in ("ordinary", "sdk", "names"):
                    root = parent / kind
                    root.mkdir(mode=0o700)
                    if kind == "names":
                        special(root, "names")
                    else:
                        tree(root, 2, 16, sdk=kind == "sdk")
                    self.assertEqual(root.stat().st_mode & 0o777, 0o700)
                    for directory, directories, files in os.walk(root):
                        for name in directories:
                            self.assertEqual((Path(directory) / name).stat().st_mode & 0o777, 0o755)
                        for name in files:
                            self.assertEqual((Path(directory) / name).stat().st_mode & 0o777, 0o644)
                self.assertEqual(parent.stat().st_mode & 0o777, 0o700)
                self.assertEqual(os.umask(0o077), 0o077)
            finally:
                os.umask(previous)

    def test_oracle_reports_bounded_expected_and_actual_metadata(self):
        expected = {"ZDAwMDA=": {"kind": "directory", "mode": 0o700}}
        actual = {"ZDAwMDA=": {"kind": "directory", "mode": 0o755}}
        detail = mismatch(expected, actual)
        self.assertEqual(detail["differences"], [{"path": "ZDAwMDA=", "field": "mode",
                                                "expected": "0700", "actual": "0755"}])
        for index in range(20):
            name = str(index) + "n" * 4096
            expected[name] = {"xattrs": {str(item): "a" * 4096 for item in range(20)}}
            actual[name] = {"xattrs": {str(item): "b" * 4096 for item in range(20)}}
        self.assertLess(len(json.dumps(mismatch(expected, actual))), 3600)

    @mock.patch("session.Sampler", FakeSampler)
    def test_later_oracle_failure_keeps_successful_samples_out_of_summaries(self):
        session = self.fake_session([{"ok": True}])
        session.close = lambda: None
        with self.assertRaisesRegex(AssertionError, "oracle failed") as failure:
            with session:
                sample = session.measured(attachment=0, timeout_ms=1000)
                raise AssertionError("oracle failed")
        self.assertEqual(failure.exception.benchmark_samples, [sample])
        self.assertTrue(sample["probe"]["ok"])
        self.assertEqual(summarize([{"case": "failed", "family": "bulk", "revision": "candidate",
            "status": "failed", "failure_samples": failure.exception.benchmark_samples}]), {})

    def test_failed_case_retains_completed_initial_phases_after_idle_or_verification(self):
        phase = {"sync_wall_ns": 30, "oracle_wall_ns": 7, "total_wall_ns": 40,
                 "sample_indices": [0]}
        reopened = {"sync_wall_ns": 10, "oracle_wall_ns": 2, "reopen_wall_ns": 5,
                    "sample_indices": [1]}
        for failure_at in ("idle", "verification", "idle-cleanup", "session-cleanup"):
            with self.subTest(failure_at=failure_at), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                sample = {"wall_ns": 30, "probe": {"ok": True}}
                session = self.fake_session([])
                session.hello = {}
                session.request = mock.Mock(return_value={"result": {}})
                session.close = mock.Mock(side_effect=RuntimeError("session cleanup failed")
                    if failure_at.endswith("cleanup") else None)
                def initial(_session, _expected, _source, _guests, _options, samples, _sentinel, **_):
                    samples.append(sample)
                    session.samples.append(sample)
                    return {"initial_sync_wall_ns": 30, "initial_convergence": phase,
                            "first_correct_visibility_ns": 15}
                family = "idle" if failure_at.startswith("idle") else "bulk"
                case = Case("fixture", family, count=1, size=4)
                message = "session cleanup failed" if failure_at.endswith("cleanup") else "case alarm"
                kind = RuntimeError if failure_at.endswith("cleanup") else TimeoutError
                with mock.patch("scenarios.Session", return_value=session), \
                     mock.patch("scenarios.sync_converged", side_effect=initial), \
                     mock.patch("scenarios.idle", side_effect=TimeoutError("case alarm")), \
                     mock.patch("scenarios.converge", side_effect=TimeoutError("case alarm")
                         if failure_at == "verification" else None, return_value=phase), \
                     mock.patch("scenarios.validate_reopened", return_value=reopened), \
                     self.assertRaisesRegex(kind, message) as failure:
                    scenarios.run_case("unused", case, root, root / "unused.log")
                detail = failure.exception.benchmark_diagnostics
                self.assertEqual(detail["initial_sync_wall_ns"], 30)
                self.assertEqual(detail["initial_convergence"],
                    {name: value for name, value in phase.items() if name != "sample_indices"})
                self.assertEqual(detail["first_correct_visibility_ns"], 15)
                self.assertNotIn("samples", detail)
                self.assertNotIn("idle_sample_indices", detail)
                self.assertEqual("post_reopen_validation" in detail, failure_at == "session-cleanup")
                self.assertEqual(failure.exception.benchmark_samples, [sample])
                session.close.assert_called_once()
                self.assertEqual(summarize([{"status": "failed", "failure_diagnostics": detail,
                    "failure_samples": [sample]}]), {})

    def test_final_fault_or_unmount_cleanup_error_keeps_completed_diagnostics(self):
        completed = {"initial_sync_wall_ns": 30,
            "initial_convergence": {"sync_wall_ns": 30, "oracle_wall_ns": 7,
                                    "total_wall_ns": 40, "sample_indices": [0]}}
        for variant, cleanup in (("batch-before-ack", "fault cleanup"), ("enospc", "unmount cleanup")):
            with self.subTest(variant=variant), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                session = self.fake_session([])
                session.hello = {}
                session.close = mock.Mock()
                observer = mock.Mock()
                observer.config.return_value = {}
                if variant == "batch-before-ack":
                    observer.close.side_effect = RuntimeError(cleanup)
                def subprocess_run(command, **_):
                    if command[0] == "umount":
                        raise RuntimeError(cleanup)
                with mock.patch("scenarios.Session", return_value=session), \
                     mock.patch("recovery.FaultObserver", return_value=observer), \
                     mock.patch("recovery.run_recovery", return_value=completed), \
                     mock.patch("scenarios.subprocess.run", side_effect=subprocess_run), \
                     self.assertRaisesRegex(RuntimeError, cleanup) as failure:
                    scenarios.run_case("unused", Case("fixture", "recovery", variant=variant,
                        count=1, size=4), root, root / "unused.log")
                self.assertEqual(failure.exception.benchmark_diagnostics["initial_sync_wall_ns"], 30)
                self.assertEqual(failure.exception.benchmark_diagnostics["initial_convergence"]["sync_wall_ns"], 30)
                session.close.assert_called_once()

    def test_failed_diagnostics_are_bounded_and_do_not_invent_incomplete_phases(self):
        maximum = (1 << 64) - 1
        detail = {"generation_ns": maximum, "initial_sync_wall_ns": maximum,
                  "first_correct_visibility_ns": maximum, "samples": ["x" * 10000],
                  "config": {"secret": "omit"}, "final_status": {"large": "x" * 10000}}
        for name in ("initial_convergence", "final_convergence", "conflict_convergence",
                     "recovery_convergence", "post_reopen_validation"):
            detail[name] = {"sync_wall_ns": maximum, "oracle_wall_ns": maximum,
                           "total_wall_ns": maximum, "reopen_wall_ns": maximum,
                           "sample_indices": list(range(10000))}
        compact = completed_diagnostics(detail)
        self.assertLess(len(json.dumps(compact).encode()), 2048)
        self.assertNotIn("samples", compact)
        self.assertNotIn("sample_indices", compact["initial_convergence"])
        self.assertEqual(completed_diagnostics({"initial_convergence": {"sync_wall_ns": 2},
            "initial_sync_wall_ns": -1, "first_correct_visibility_ns": None}), {})
        self.assertEqual(completed_diagnostics({"generation_ns": True, "initial_sync_wall_ns": 1 << 64}), {})
        original = TimeoutError("original")
        with self.assertRaises(TimeoutError) as failure, retain_diagnostics({}):
            raise original
        self.assertIs(failure.exception, original)
        self.assertFalse(hasattr(original, "benchmark_diagnostics"))

    def test_case_completion_follows_persisted_cleanup_status_with_bounded_error(self):
        import run
        events, clock = [], [0]
        error = TimeoutError("case alarm\n" + "\x1b" + "detail" * 200)
        error.benchmark_diagnostics = completed_diagnostics({"initial_sync_wall_ns": 30})
        error.benchmark_samples = [{"wall_ns": 30}]
        def cleanup(root, parent):
            clock[0] += 2_000_000_000
            remove_owned(root, parent)
        def persisted(value):
            if value["records"]:
                row = value["records"][-1]
                events.append(("persisted", row["revision"], row["status"], row["case_elapsed_ns"]))
        def output(line, **kwargs):
            if line.startswith("Benchmark completed "):
                self.assertEqual(events[-1][0], "persisted")
                self.assertEqual(kwargs, {"flush": True})
                events.append(("printed", line))
        with mock.patch.object(run.time, "monotonic_ns", side_effect=lambda: clock[0]), \
             mock.patch.object(run, "print", side_effect=output, create=True):
            code, report, count, _ = self.child_fixture([error, {"samples": [{"wall_ns": 1}]}],
                case_cleanup=cleanup, report_hook=persisted)
        self.assertEqual((code, count), (1, 2))
        rows = report["records"]
        self.assertTrue(all(row["case_elapsed_ns"] == 2_000_000_000 for row in rows))
        self.assertEqual(rows[0]["failure_diagnostics"], error.benchmark_diagnostics)
        self.assertEqual(rows[0]["failure_samples"], error.benchmark_samples)
        self.assertNotIn("baseline", report["summary"].get("fixture-case", {}))
        printed = [event[1] for event in events if event[0] == "printed"]
        self.assertEqual(len(printed), 2)
        self.assertIn("failed in 2.0s including cleanup", printed[0])
        self.assertIn("passed in 2.0s including cleanup", printed[1])
        self.assertNotIn("\n", printed[0])
        self.assertNotIn("\x1b", printed[0])
        self.assertLess(len(printed[0]), 1024)
        line = completion_line(dict(rows[0], cleanup_error="final cleanup failure"))
        self.assertIn("final cleanup failure", line)
        self.assertNotIn("case alarm", line)

    @mock.patch("session.Sampler", FakeSampler)
    def test_typed_pass_resume_keeps_every_attempt_and_original_deadline(self):
        outcomes = [{"ok": False, "interruption": "budget-exhausted", "error": "budget"},
                    {"ok": False, "interruption": "yielded", "error": "yield"}, {"ok": True}]
        session = self.fake_session(outcomes)
        sample = session.measured(attachment=0, timeout_ms=1000)
        self.assertTrue(sample["probe"]["ok"])
        self.assertEqual(sample["resumed_passes"], outcomes[:-1])
        deadlines = [arguments["timeout_ms"] for _, arguments in session.calls]
        self.assertTrue(all(0 < value <= 1000 for value in deadlines))
        self.assertEqual(deadlines, sorted(deadlines, reverse=True))
        self.assertTrue(all(0 < arguments["timeout"] <= 1 for _, arguments in session.calls))

    @mock.patch("session.Sampler", FakeSampler)
    def test_reconnect_and_response_reads_share_original_deadline(self):
        clock = [10.0]
        interrupted = {"ok": False, "interruption": "budget-exhausted", "reconnect_required": True}
        session = self.fake_session([interrupted, {}, {"ok": True}])
        original = session.request
        def request(command, **arguments):
            result = original(command, **arguments)
            clock[0] += 0.2
            return result
        session.request = request
        with mock.patch("session.time.monotonic", side_effect=lambda: clock[0]):
            sample = session.measured(attachment=3, timeout_ms=1000)
        self.assertEqual([command for command, _ in session.calls], ["sync", "reconnect", "sync"])
        for (_, arguments), expected in zip(session.calls, [1.0, 0.8, 0.6]):
            self.assertAlmostEqual(arguments["timeout"], expected)
        self.assertEqual(sample["resumed_passes"], [interrupted])
        self.assertEqual(sample["reconnects"][0]["attachment"], 3)

    @mock.patch("session.Sampler", FakeSampler)
    def test_deadline_failure_preserves_completed_pass_evidence(self):
        clock = [10.0]
        interrupted = {"ok": False, "interruption": "budget-exhausted"}
        session = self.fake_session([interrupted])
        original = session.request
        def request(command, **arguments):
            result = original(command, **arguments)
            clock[0] += 1.1
            return result
        session.request = request
        with mock.patch("session.time.monotonic", side_effect=lambda: clock[0]):
            with self.assertRaises(SyncFailure) as failure:
                session.measured(attachment=0, timeout_ms=1000)
        self.assertEqual(len(session.calls), 1)
        self.assertEqual(failure.exception.sample["probe"], interrupted)
        self.assertIn("original deadline", failure.exception.sample["controller_error"])
        self.assertEqual(failure.exception.sample["processes"], {"scope": "test"})

    def test_worker_poll_acknowledge_and_resubmit_share_deadline(self):
        clock = [10.0]
        yielded = {"ok": False, "result": {"worker_result": {"state": "yielded"}}}
        session = self.fake_session([{"done": True, "outcome": yielded}, {},
                                     {"operation_id": "second"}, {"done": True, "outcome": {"ok": True}}, {}])
        session.operations = {"first": 2}
        original = session.request
        def request(command, **arguments):
            result = original(command, **arguments)
            clock[0] += 0.1
            return result
        session.request = request
        with mock.patch("session.time.monotonic", side_effect=lambda: clock[0]):
            result = session.wait("first", timeout=1)
        self.assertEqual([command for command, _ in session.calls],
                         ["poll", "acknowledge", "start", "poll", "acknowledge"])
        for (_, arguments), expected in zip(session.calls, [1.0, 0.9, 0.8, 0.7, 0.6]):
            self.assertAlmostEqual(arguments["timeout"], expected)
        self.assertEqual(result["yielded_passes"], [yielded])
        self.assertEqual(session.operations, {})

    @mock.patch("session.Sampler", FakeSampler)
    def test_generic_timeout_and_intentional_fault_are_not_retried(self):
        session = self.fake_session([{"ok": False, "error": "I/O timed out", "interruption": None}])
        with self.assertRaises(SyncFailure):
            session.measured(attachment=0, timeout_ms=1000)
        self.assertEqual(len(session.calls), 1)
        session = self.fake_session([{"ok": False, "error": "budget", "interruption": "budget-exhausted"}])
        sample = session.measured(attachment=0, timeout_ms=1000, allow_error=True)
        self.assertFalse(sample["probe"]["ok"])
        self.assertEqual(len(session.calls), 1)

    @mock.patch("session.Sampler", FakeSampler)
    def test_repeated_budget_expiry_has_a_finite_attempt_bound(self):
        session = self.fake_session([{"ok": False, "error": "budget", "interruption": "budget-exhausted"}] * 100)
        with self.assertRaises(SyncFailure) as failure:
            session.measured(attachment=0, timeout_ms=1000)
        self.assertEqual(len(session.calls), 64)
        self.assertEqual(len(failure.exception.sample["resumed_passes"]), 63)

    def test_shards_partition_every_case_and_keep_complete_pairs(self):
        inventory = shard_inventory()
        self.assertEqual(tuple(inventory), SHARDS)
        self.assertEqual(inventory["guests"], list(GUEST_CASES))
        rows = [row for shard in SHARDS for row in expected_records(shard)]
        self.assertEqual(len(rows), len(set(rows)))
        for case in full_matrix():
            actual = [row for row in rows if row[0] == case.name]
            if case.family == "recovery" and case.variant in FAULT_POINTS:
                self.assertEqual(actual, [(case.name, 0, "instrumented-candidate")])
            else:
                self.assertEqual(set(actual), {(case.name, pair, revision) for pair in range(case.pairs)
                    for revision in ("baseline", "candidate")})

    def test_batch_recovery_uses_small_siblings_and_only_instrumented_candidate(self):
        case = next(case for case in full_matrix() if case.name == "recovery-batch-before-ack")
        self.assertEqual(expected_records("recovery", case.name),
                         [(case.name, 0, "instrumented-candidate")])
        with tempfile.TemporaryDirectory() as directory, mock.patch("scenarios.Session") as session, \
                mock.patch("recovery.FaultObserver") as observer:
            root = Path(directory)
            observer.return_value.config.return_value = {}
            session.side_effect = RuntimeError("fixture generated")
            with self.assertRaisesRegex(RuntimeError, "fixture generated"):
                scenarios.run_case("unused", case, root, root / "unused.log")
            files = list((root / "source" / "d0000").iterdir())
            self.assertEqual(len(files), 64)
            self.assertTrue(all(path.stat().st_size == 4096 for path in files))
            self.assertEqual(len({path.read_bytes() for path in files}), 64)
            self.assertFalse((root / "source" / "payload").exists())
            observer.return_value.close.assert_called_once()

    def test_exact_case_keeps_configured_pairs_and_partial_failure_evidence(self):
        name = "bulk-local-medium-host-to-vm-default"
        for failed in (False, True):
            outcomes = [{"samples": [{"wall_ns": 1}]} for _ in range(6)]
            if failed:
                outcomes[0] = TimeoutError("baseline timed out")
            code, report, count, _ = self.child_fixture(outcomes, case_name=name)
            self.assertEqual(code, 1 if failed else 0)
            self.assertEqual(count, 6)
            self.assertEqual(report["status"], "failed" if failed else "partial")
            self.assertEqual(report["selected_status"], "failed" if failed else "passed")
            self.assertFalse(report["complete"])
            self.assertEqual(report["scope"], "partial")
            self.assertEqual(report["full_shard_engine_rows"], 36)
            self.assertEqual(len(report["omitted_cases"]), 5)
            self.assertEqual([(row["case"], row["pair"], row["revision"]) for row in report["records"]],
                             expected_records("bulk-local-medium", name))
            self.assertTrue(all(row["case_config"]["count"] == 4096 and
                                row["case_config"]["size"] == 65536 and row["case_config"]["pairs"] == 3
                                for row in report["records"]))

    def test_case_selection_preserves_special_pair_counts_and_rejects_guest_filter(self):
        for shard, name, count in (("interactive", "interactive-host-to-vm-edit", 2),
                                    ("recovery", "recovery-plan-durable", 1)):
            rows = expected_records(shard, name)
            self.assertEqual(len(rows), count)
            self.assertEqual(rows, [row for row in expected_records(shard) if row[0] == name])
        for shard, name in (("guests", "guest-cold"), ("bulk-local-large", "objects-warm"),
                            ("objects", "objects-*"), ("objects", None)):
            with self.subTest(shard=shard, name=name), self.assertRaises(ValueError):
                selected_cases(shard, name)
        self.assertEqual(selected_cases("guests"), list(GUEST_CASES))

    def test_controller_rejects_reordered_recorded_pairs(self):
        name = "bulk-local-medium-host-to-vm-default"
        def reorder(report):
            if len(report["records"]) == 2:
                report["records"][0], report["records"][1] = report["records"][1], report["records"][0]
        outcomes = [{"samples": [{"wall_ns": 1}]} for _ in range(6)]
        code, report, count, _ = self.child_fixture(outcomes, case_name=name, report_hook=reorder)
        self.assertEqual(count, 6)
        self.assertEqual(code, 1)
        self.assertEqual(report["status"], "failed")
        self.assertEqual(report["selected_status"], "failed")
        self.assertIn("in order", report["error"])

    def test_selected_case_reaches_namespace_and_failed_setup_report(self):
        import run
        name = "bulk-local-medium-host-to-vm-default"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            args = SimpleNamespace(bundle=root, results=root, fixtures=root, inside=False,
                                   shard="bulk-local-medium", case=name)
            with mock.patch.object(run, "arguments", return_value=args), \
                    mock.patch.object(run.signal, "signal"), mock.patch.object(run.os, "geteuid", return_value=0), \
                    mock.patch.object(run, "bundle_manifest", return_value={}), \
                    mock.patch.object(run, "staged_bundle", return_value=contextlib.nullcontext(root)), \
                    mock.patch.object(run.subprocess, "Popen", side_effect=PermissionError("fixture")) as launch:
                self.assertEqual(run.main(), 1)
            command = launch.call_args.args[0]
            self.assertEqual(command[command.index("--case") + 1], name)
            report = json.loads((root / "performance.json").read_text())
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["selected_status"], "failed")
            self.assertEqual(report["records"], [])
            self.assertEqual(len(report["expected_records"]), 6)
            self.assertEqual(report["required_cases"], [name])
            self.assertEqual(len(report["omitted_cases"]), 5)
            self.assertFalse(report["complete"])

    def test_generator_is_repeatable_and_unique_by_file_and_block(self):
        self.assertEqual(block(10, 20), block(10, 20))
        self.assertNotEqual(block(10, 20), block(11, 20))
        self.assertNotEqual(block(10, 20), block(10, 21))

    def test_oracle_detects_content_mode_xattr_and_link_changes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tree(root, 4, 100)
            os.link(root / "d0000/f000000", root / "linked")
            os.symlink("d0000/f000000", root / "symlink")
            expected = snapshot(root)
            verify(root, expected)
            (root / "linked").unlink()
            write_file(root / "linked", 100, 0)
            with self.assertRaises(AssertionError):
                verify(root, expected)
            expected = snapshot(root)
            (root / "linked").chmod(0o600)
            with self.assertRaises(AssertionError):
                verify(root, expected)
            expected = snapshot(root)
            os.setxattr(root / "linked", "user.firemage-bench", b"changed")
            with self.assertRaises(AssertionError):
                verify(root, expected)
            expected = snapshot(root)
            (root / "linked").write_bytes(b"other")
            with self.assertRaises(AssertionError):
                verify(root, expected)

    def test_raw_names_and_skipped_special_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            special(root, "names")
            raw = snapshot(root)
            self.assertIn(encode(b"invalid-\xff"), raw)
            sock = socket.socket(socket.AF_UNIX)
            try:
                sock.bind(str(root / "socket"))
                self.assertEqual(raw, snapshot(root))
            finally:
                sock.close()

    def test_parser_rejects_non_objects_incomplete_and_oversized_lines(self):
        self.assertEqual(json_line(b'{"ok":true}\n'), {"ok": True})
        for data in (b"[]\n", b"{}", b'{"x":1,"x":2}\n', b'{"x":NaN}\n', b"{" + b" " * 33 + b"}\n"):
            with self.assertRaises(ValueError):
                json_line(data, 32)

    def test_cleanup_requires_owned_immediate_child_and_rejects_symlinks(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            owned = owned_root(parent, "owned")
            (owned / "data").write_text("generated")
            link = parent / "link"
            link.symlink_to(owned, target_is_directory=True)
            with self.assertRaises(ValueError):
                remove_owned(link, parent)
            with self.assertRaises(ValueError):
                remove_owned(parent, parent)
            remove_owned(owned, parent)
            self.assertFalse(owned.exists())


class WorkerDiagnosticTests(unittest.TestCase):
    def test_worker_ready_read_respects_the_original_deadline(self):
        with tempfile.TemporaryDirectory() as temporary:
            config = {"root": temporary, "mode": "worker"}
            with mock.patch("session.os.geteuid", return_value=1000), \
                 mock.patch("session.subprocess.Popen"), mock.patch("session.threading.Thread"), \
                 mock.patch("session.time.monotonic", return_value=100), \
                 mock.patch.object(Session, "_line", side_effect=ValueError("stop before ready")) as line, \
                 mock.patch.object(Session, "close", autospec=True, side_effect=lambda instance: instance.log.close()):
                with self.assertRaisesRegex(ValueError, "stop before ready"):
                    Session("probe", config, Path(temporary) / "log", deadline=102)
            line.assert_called_once_with(2)

    def test_final_worker_evidence_failure_retains_completed_operation_samples(self):
        samples = [{"probe": {"ok": True}, "wall_ns": 10}]
        result = {"samples": samples, "worker_memory": {"status": "incomplete"}}
        with self.assertRaises(ValueError) as failure:
            with retain_diagnostics(result):
                raise ValueError("worker concurrency evidence incomplete")
        self.assertEqual(failure.exception.benchmark_samples, samples)
        self.assertEqual(failure.exception.benchmark_worker_memory, result["worker_memory"])

    def test_worker_stop_during_cleanup_retains_completed_evidence(self):
        import worker_diagnostic as diagnostic
        for signum, failure_type in ((signal.SIGTERM, StopRequested), (signal.SIGALRM, TimeoutError)):
            with self.subTest(signal=signum), tempfile.TemporaryDirectory() as temporary:
                memory = {"status": "complete"}
                session = mock.Mock(process=SimpleNamespace(pid=10), operations={}, samples=[])
                session.request.return_value = {"result": {}}
                session.close.side_effect = lambda: contract.interrupted(signum, None)
                tracker = mock.Mock(bound=[(11, 2), (12, 3)])
                tracker.finish.return_value = memory
                sampler = mock.Mock()
                sampler.finish.return_value = {"samples": 2, "error": None}
                def synced(*_):
                    sample = {"wall_ns": 10, "probe": {"ok": True}}
                    session.samples.append(sample)
                    return sample
                with contextlib.ExitStack() as stack:
                    for name, value in {"_stop_signal": None, "_case_expired": False, "_cleanup_depth": 0}.items():
                        stack.enter_context(mock.patch.object(contract, name, value))
                    for name, replacement in {"Session": mock.Mock(return_value=session),
                            "Sampler": mock.Mock(return_value=sampler), "WriterTracker": mock.Mock(return_value=tracker),
                            "bind_writer": mock.Mock(side_effect=[(11, 2), (12, 3)]), "background_sync": synced,
                            "tree": mock.Mock(), "snapshot": mock.Mock(return_value={}),
                            "storage_bytes": mock.Mock(return_value=0), "verify_roots": mock.Mock()}.items():
                        stack.enter_context(mock.patch.object(diagnostic, name, replacement))
                    case = Case("test", "idle", "worker", "vm-to-host", "sdk", count=1)
                    with self.assertRaises(failure_type) as failure:
                        diagnostic.run_worker_diagnostic("probe", case, Path(temporary), Path(temporary)/"log", deadline=float("inf"))
                self.assertEqual(len(failure.exception.benchmark_samples), 2)
                self.assertEqual(failure.exception.benchmark_worker_memory, memory)
                self.assertIn("initial_convergence", failure.exception.benchmark_diagnostics)
                self.assertIn("post_reopen_validation", failure.exception.benchmark_diagnostics)

    def proc_writer(self, root, pid, start, threads=2, command=None, state="S"):
        directory = root / str(pid)
        directory.mkdir(exist_ok=True)
        fields = ["0"] * 22
        for index, value in {0: state, 17: threads, 19: start, 20: 1000000, 21: 10}.items():
            fields[index] = str(value)
        (directory / "stat").write_text(f"{pid} (worker) " + " ".join(fields))
        (directory / "cmdline").write_bytes(command or b"/worker\0--internal-mount-worker\0")
        (directory / "status").write_text("Uid:\t1000\t1000\t1000\t1000\nNoNewPrivs:\t1\nSeccomp:\t2\nVmPeak:\t1024 kB\nVmHWM:\t128 kB\n")
        (directory / "limits").write_text("Max address space         2147483648 2147483648 bytes\nMax open files         128 128 files\nMax core file size         0 0 bytes\n")
        from worker_memory import process_record
        return process_record(directory)

    def test_exact_writer_policy_thread_peaks_and_reopen_evidence(self):
        from worker_memory import WriterTracker, validate_evidence
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tracker = WriterTracker(root)
            wrapper = self.proc_writer(root, 10, 1, command=b"/usr/bin/bwrap\0/worker\0--internal-mount-worker\0")
            tracker.observe(wrapper)
            self.assertIsNone(tracker.bind())
            tracker.observe(self.proc_writer(root, 11, 2))
            first = tracker.bind()
            tracker.observe(self.proc_writer(root, 11, 2, threads=5))
            tracker.checkpoint(first)
            self.proc_writer(root, 11, 2, state="Z")
            tracker.ensure_exited(first)
            tracker.observe(self.proc_writer(root, 12, 3))
            second = tracker.bind()
            tracker.checkpoint(second)
            self.proc_writer(root, 12, 3, state="Z")
            tracker.ensure_exited(second)
            evidence = tracker.finish()
            validate_evidence(evidence, complete=True)
            self.assertEqual([row["pid"] for row in evidence["writers"]], [11, 12])
            self.assertEqual(evidence["writers"][0]["peaks"]["threads"], 5)
            self.assertEqual(evidence["writers"][0]["peaks"]["kernel_peak_virtual_bytes"], 1048576)
            changed = copy.deepcopy(evidence)
            changed["writers"][0]["peaks"]["threads"] = 2
            for name in ("latest", "final"):
                changed["writers"][0][name]["threads"] = 2
            with self.assertRaisesRegex(ValueError, "concurrency evidence"):
                validate_evidence(changed, complete=True)

    def test_writer_rejects_changed_limits_and_pid_reuse_before_final_observation(self):
        from worker_memory import WriterTracker
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tracker = WriterTracker(root)
            record = self.proc_writer(root, 11, 2)
            (root / "11/limits").write_text("Max address space 4294967296 4294967296 bytes\nMax open files 128 128 files\nMax core file size 0 0 bytes\n")
            tracker.observe(record)
            self.assertEqual(tracker.evidence()["status"], "collecting")
            with self.assertRaises(RuntimeError):
                tracker.bind()
            self.assertEqual(tracker.evidence()["status"], "incomplete")
            tracker = WriterTracker(root)
            tracker.observe(self.proc_writer(root, 11, 2))
            identity = tracker.bind()
            self.proc_writer(root, 11, 3)
            with self.assertRaisesRegex(RuntimeError, "exited"):
                tracker.checkpoint(identity)
            self.assertEqual(tracker.finish()["status"], "incomplete")

    def test_writer_preserves_startup_peaks_but_requires_policy_at_ready_binding(self):
        from worker_memory import WriterTracker
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tracker = WriterTracker(root)
            record = self.proc_writer(root, 11, 2, threads=1)
            (root / "11/status").write_text("Uid:\t1000\t1000\t1000\t1000\nNoNewPrivs:\t1\nSeccomp:\t0\nVmPeak:\t8192 kB\nVmHWM:\t512 kB\n")
            (root / "11/limits").write_text("Max address space unlimited unlimited bytes\nMax open files 4096 4096 files\n")
            tracker.observe(record)
            startup = tracker.evidence()
            self.assertEqual(startup["status"], "collecting")
            self.assertIsNone(startup["writers"][0]["policy"])
            self.assertIsNone(startup["writers"][0]["initial"])
            record = self.proc_writer(root, 11, 2, threads=2)
            self.assertEqual(tracker.bind(), (11, 2))
            writer = tracker.evidence()["writers"][0]
            self.assertEqual(writer["initial"]["threads"], 2)
            self.assertEqual(writer["peaks"]["kernel_peak_virtual_bytes"], 8192 * 1024)
            self.assertEqual(writer["peaks"]["kernel_peak_rss_bytes"], 512 * 1024)
            (root / "11/limits").write_text("Max address space 2147483648 2147483648 bytes\nMax open files 4096 4096 files\nMax core file size 0 0 bytes\n")
            tracker.observe(record, force=True)
            self.assertEqual(tracker.evidence()["status"], "incomplete")

    def test_writer_discovery_rechecks_same_identity_after_exec(self):
        from worker_memory import WriterTracker
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tracker = WriterTracker(root)
            record = self.proc_writer(root, 11, 2, command=b"/usr/bin/bwrap\0/worker\0--internal-mount-worker\0")
            with mock.patch("worker_memory.time.monotonic_ns", return_value=10):
                tracker.observe(record)
            self.assertIsNone(tracker.bind())
            self.proc_writer(root, 11, 2)
            with mock.patch("worker_memory.time.monotonic_ns", return_value=1_000_000_010):
                tracker.observe(record)
            self.assertEqual(tracker.bind(), (11, 2))

    def worker_session(self, states):
        session = SimpleNamespace(operations={}, samples=[], calls=[])
        outcomes = iter(states)
        def request(command, **arguments):
            session.calls.append((command, arguments))
            if command == "background_start":
                return {"result": {"operation_id": str(len(session.calls))}}
            if command == "poll":
                state = next(outcomes)
                return {"result": {"done": True, "outcome": {"ok": state == "committed",
                    "result": {"worker_result": {"state": state}}}}}
            if command == "status":
                return {"result": {"worker": {"attachments": 1, "source_connected": True,
                    "source_failed": False, "error": None, "failed_attachments": [],
                    "attachment_errors": {}, "attachment_states": {"guest-0": "live"}, "revision": 1}}}
            return {"result": {}}
        session.request = request
        return session

    def test_background_driver_resumes_only_typed_yield_and_acknowledges_each_result(self):
        import worker_diagnostic as diagnostic
        session = self.worker_session(["yielded", "committed"])
        with mock.patch("worker_diagnostic.time.monotonic", return_value=10), mock.patch("worker_diagnostic.ensure_running"):
            sample = diagnostic.background_sync(session, 100)
        commands = [command for command, _ in session.calls]
        self.assertEqual(commands.count("background_start"), 2)
        self.assertEqual(commands.count("acknowledge"), 2)
        self.assertEqual(sample["resumed_passes"][0]["result"]["worker_result"]["state"], "yielded")
        self.assertEqual(session.operations, {})
        session = self.worker_session(["failed"])
        with mock.patch("worker_diagnostic.time.monotonic", return_value=10), mock.patch("worker_diagnostic.ensure_running"):
            with self.assertRaisesRegex(RuntimeError, "did not commit"):
                diagnostic.background_sync(session, 100)
        self.assertEqual([name for name, _ in session.calls].count("background_start"), 1)
        self.assertEqual(session.samples[0]["probe"]["result"]["worker_result"]["state"], "failed")

    def test_background_deadline_and_cleanup_do_not_admit_more_work(self):
        import worker_diagnostic as diagnostic
        session = self.worker_session(["failed"])
        with mock.patch("session.time.monotonic", return_value=100), mock.patch("worker_diagnostic.ensure_running"):
            with self.assertRaises(TimeoutError):
                diagnostic.background_sync(session, 99)
        self.assertEqual(session.calls, [])
        session.operations["pending"] = 0
        with mock.patch("session.time.monotonic", return_value=100):
            diagnostic.cancel_outstanding(session)
        self.assertEqual([name for name, _ in session.calls], ["cancel", "poll", "acknowledge"])
        self.assertEqual(session.operations, {})


if __name__ == "__main__":
    unittest.main()
