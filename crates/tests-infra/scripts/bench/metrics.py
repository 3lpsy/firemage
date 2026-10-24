"""Live owned-process accounting. Peak RSS is sampled, never a rusage delta."""
import os
import collections
import copy
import json
import socket
from pathlib import Path
import threading
import time

from oracle import storage_bytes
from report import (BATCH_LIMIT, BATCH_SCHEMA, batch_counters, progress,
                    validate_batch_evidence, validate_batch_observation)
from contract import json_line

PHASES = {"preparing", "scanning-source", "scanning-guest", "planning", "staging", "applying", "committing", "complete"}
COUNTERS = {"entries_scanned", "bytes_hashed", "bytes_staged", "bytes_transferred", "operations_completed", "elapsed_ms", "budget_remaining_ms"}
METRICS = {"throttle_ns", "transport_bytes", "recovery_bytes_verified", "staging_bytes_total", "staging_bytes_ready",
           "object_directory_flushes", "destination_batch_operations", "destination_batch_parent_flushes",
           "recovery_packs_created", "recovery_pack_members", "recovery_pack_file_flushes",
           "recovery_pack_evacuated_bytes", "recovery_store_bytes"}


def unsigned(value):
    return type(value) is int and 0 <= value <= (1 << 64)-1


def validate_activity(activity):
    if (not isinstance(activity, dict) or set(activity)-COUNTERS-{"phase", "operations_total", "metrics"}
            or activity.get("phase") not in PHASES or any(not unsigned(activity.get(key)) for key in COUNTERS)
            or activity.get("operations_total") is not None and not unsigned(activity["operations_total"])):
        raise ValueError("invalid activity counters or phase")
    metrics = activity.get("metrics", {})
    if (not isinstance(metrics, dict) or set(metrics)-METRICS-{"phase_ns", "first_durable_effect_ns"}
            or any(not unsigned(value) for key, value in metrics.items() if key in METRICS)
            or metrics.get("first_durable_effect_ns") is not None and not unsigned(metrics["first_durable_effect_ns"])):
        raise ValueError("invalid activity metrics")
    phases = metrics.get("phase_ns", {})
    if not isinstance(phases, dict) or set(phases)-PHASES or any(not unsigned(value) for value in phases.values()):
        raise ValueError("invalid phase durations")


class BatchTiming:
    """Process-cumulative attribution, with immutable terminal checkpoint facts."""
    def __init__(self, mode):
        self.mode, self.coordinator_pid = mode, 0
        self.lock = threading.RLock()
        self.owned, self.streams, self.by_owner, self.pending = {}, {}, {}, {}
        self.checkpoints, self.reasons = [], []
        self.binding = True
        self.retained_bytes = 1024

    def fail(self, reason):
        with self.lock:
            reason = str(reason)[:256]
            if reason not in self.reasons and len(self.reasons) < 8:
                self.reasons.append(reason)
                progress(batch_timing=self.live())

    def reserve(self, before, after, records=0):
        size = lambda value: len(json.dumps(value, separators=(",", ":")).encode()) if value is not None else 0
        change = size(after) - size(before) + (64 if before is None else 0)
        if (self.retained_bytes + change > BATCH_LIMIT - 4096 or
                len(self.streams) * 3 + len(self.checkpoints) + records > 2048):
            self.fail("batch evidence retention bound reached")
            return False
        self.retained_bytes += change
        return True

    def rebind(self):
        with self.lock:
            self.binding = True

    def bind(self, pids, coordinator_pid):
        with self.lock:
            try:
                if not isinstance(pids, list) or len(pids) != (2 if self.mode == "protocol" else 1):
                    raise ValueError("batch timing requires exact owned process identities")
                owned = {}
                for item in pids:
                    if (not isinstance(item, dict) or set(item) != ({"pid", "proc_starttime", "role", "attachment"}
                            if item.get("role") == "endpoint" else {"pid", "proc_starttime", "role"})
                            or item["role"] not in ("coordinator", "endpoint")
                            or not unsigned(item["pid"]) or item["pid"] == 0 or not unsigned(item["proc_starttime"])
                            or item["role"] == "endpoint" and (type(item["attachment"]) is not int or item["attachment"] != 0)):
                        raise ValueError("invalid owned timing process")
                    key = item["pid"], item["proc_starttime"], item["role"]
                    owned[key] = dict(item, attachment=0 if item["role"] == "endpoint" else None)
                roles = sorted(item["role"] for item in owned.values())
                if (roles != (["coordinator", "endpoint"] if self.mode == "protocol" else ["coordinator"])
                        or next(item["pid"] for item in owned.values() if item["role"] == "coordinator") != coordinator_pid):
                    raise ValueError("timing ownership differs from launched coordinator")
                self.coordinator_pid = coordinator_pid
                for key in set(self.owned) - set(owned):
                    instance = self.by_owner.get(key)
                    if instance:
                        self.streams[instance]["retired"] = True
                        if self.streams[instance]["final"] is None:
                            self.fail("endpoint retired without fresh terminal timing")
                self.owned, self.binding = owned, False
                pending, self.pending = self.pending, {}
                for value in pending.values():
                    try:
                        self.accept(value)
                    except ValueError as error:
                        self.fail(error)
            except (ValueError, TypeError, KeyError) as error:
                self.fail(error)

    def accept(self, value):
        validate_batch_observation(value, time.monotonic_ns())
        key = value["pid"], value["proc_starttime"], value["role"]
        with self.lock:
            if key not in self.owned:
                retired = self.streams.get(self.by_owner.get(key))
                if retired is not None and retired["retired"]:
                    final = retired["final"]
                    if (final is None or value["instance"] != final["instance"] or value["error"] is not None
                            or value["snapshot"] != final["snapshot"]):
                        raise ValueError("retired process changed after its terminal boundary")
                    return
                if self.binding:
                    if key not in self.pending and len(self.pending) >= 16:
                        self.fail("pre-identity timing buffer exhausted")
                    else:
                        self.pending[key] = value
                    return
                raise ValueError("timing process is not an owned identity")
            instance = value["instance"]
            prior_instance = self.by_owner.get(key)
            if prior_instance is not None and prior_instance != instance:
                raise ValueError("timing instance changed within the same process")
            stream = self.streams.get(instance)
            if stream is not None and stream["owned"] != self.owned[key]:
                raise ValueError("timing instance reused by a different process")
            previous = stream["latest"] if stream else None
            if previous and (value["sequence"] <= previous["sequence"] or value["snapshot_start_ns"] < previous["snapshot_start_ns"]
                             or value["dropped"] < previous["dropped"]):
                raise ValueError("regressing process timing observation")
            snapshot = value["snapshot"]
            if previous and previous["snapshot"] is not None and snapshot is not None:
                if previous["snapshot"]["schema"] != snapshot["schema"]:
                    raise ValueError("batch snapshot schema changed within a process")
                if any(after < before for before, after in zip(batch_counters(previous["snapshot"]), batch_counters(snapshot))):
                    raise ValueError("regressing cumulative batch counters")
            updated = dict(stream) if stream else dict(owned=self.owned[key], initial=None, final=None, retired=False)
            updated["latest"] = value
            if snapshot is None or snapshot["saturated"]:
                self.fail(value["error"] or "batch timing counter saturation")
            elif stream is None:
                if any(batch_counters(snapshot) + [snapshot["active_batches"]]):
                    self.fail("timing process lacks a zero-work initial snapshot")
                else:
                    updated["initial"] = value
            if self.reserve(stream, updated, records=3 if stream is None else 0):
                self.streams[instance], self.by_owner[key] = updated, instance
            progress(batch_timing=self.live())

    def live(self, status=None):
        with self.lock:
            return dict(schema=BATCH_SCHEMA, status=status or ("incomplete" if self.reasons else "collecting"),
                        processes=[self.streams[self.by_owner[key]]["latest"] for key in self.owned if key in self.by_owner],
                        reasons=list(self.reasons))

    def wait_initial(self, timeout):
        deadline = time.monotonic() + max(0, min(3, timeout))
        while True:
            with self.lock:
                if self.owned and all(key in self.by_owner and self.streams[self.by_owner[key]]["initial"] is not None for key in self.owned):
                    return
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                self.fail("initial batch timing evidence unavailable")
                return
            time.sleep(min(.01, remaining))

    def checkpoint(self, request, reply_ns, timeout):
        deadline = time.monotonic() + max(0, min(3, timeout))
        observations = []
        while True:
            with self.lock:
                observations = []
                for key in self.owned:
                    instance = self.by_owner.get(key)
                    latest = self.streams[instance]["latest"] if instance else None
                    snapshot = latest["snapshot"] if latest else None
                    if (latest and latest["snapshot_start_ns"] >= reply_ns and snapshot is not None
                            and not snapshot["saturated"] and snapshot["active_batches"] == 0):
                        observations.append(latest)
                if self.owned and len(observations) == len(self.owned):
                    break
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                self.fail("fresh zero-active post-reply timing unavailable for " + request)
                break
            time.sleep(min(.01, remaining))
        with self.lock:
            qualified = []
            for observation in observations:
                instance = observation["instance"]
                stream = self.streams[instance]
                updated = dict(stream, final=observation)
                if self.reserve(stream, updated):
                    self.streams[instance] = updated
                    qualified.append(dict(instance=instance, sequence=observation["sequence"], snapshot_start_ns=observation["snapshot_start_ns"],
                        **{key: observation["snapshot"][key] for key in ("started_batches", "finished_batches", "active_batches")}))
            checkpoint = dict(request_id=request, reply_received_ns=reply_ns, observations=qualified)
            if self.reserve(None, checkpoint, records=1):
                self.checkpoints.append(checkpoint)
                return len(self.checkpoints)-1
            return None

    def evidence(self):
        with self.lock:
            if not self.checkpoints or any(stream["initial"] is None or stream["final"] is None for stream in self.streams.values()):
                self.fail("initial or terminal process evidence missing")
            value = copy.deepcopy(dict(schema=BATCH_SCHEMA, status="incomplete" if self.reasons else "complete", reasons=list(self.reasons),
                mode=self.mode, coordinator_pid=self.coordinator_pid, instances=self.streams, checkpoints=self.checkpoints))
            try:
                validate_batch_evidence(value, self.mode)
            except ValueError as error:
                self.fail(error)
                value.update(status="incomplete", reasons=list(self.reasons))
            progress(batch_timing=self.live(value["status"]))
            return value


class ActivityReceiver:
    def __init__(self, batch_mode=None):
        self.receiver, self.sender = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
        self.receiver.settimeout(0.2)
        self.lock, self.stop = threading.Lock(), threading.Event()
        self.identity, self.latest, self.sequence = None, None, 0
        self.rejected, self.error, self.accepted, self.health = 0, None, 0, None
        self.window = collections.deque(maxlen=64)
        self.thread = None
        self.batch = BatchTiming(batch_mode) if batch_mode is not None else None

    def start(self):
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def begin(self, request, attachment):
        with self.lock:
            self.identity, self.sequence, self.latest, self.accepted = (request, attachment), 0, None, 0
            self.health = None
            self.window.clear()
            progress(request_id=request, attachment=attachment, activity=None,
                     activity_received_ns=None, activity_available=True)

    def accept(self, data, flags=0):
        value = json_line(data+b"\n", maximum=16385)
        if flags & socket.MSG_TRUNC or len(data) > 16384:
            raise ValueError("truncated or oversized telemetry datagram")
        if isinstance(value, dict) and value.get("type") == "batch-timing" and self.batch is not None:
            self.batch.accept(value)
            return
        if (flags & socket.MSG_TRUNC or len(data) > 16384 or not isinstance(value, dict)
                or set(value) != {"schema", "type", "request_id", "attachment", "sequence", "elapsed_ns", "activity"}
                or type(value["schema"]) is not int or value["schema"] != 1 or value["type"] != "activity"
                or not all(unsigned(value[key]) for key in ("attachment", "sequence", "elapsed_ns"))
                or value["sequence"] == 0 or not isinstance(value["activity"], dict)):
            raise ValueError("invalid activity datagram")
        with self.lock:
            if (value["request_id"], value["attachment"]) != self.identity or value["sequence"] <= self.sequence:
                raise ValueError("stale or mismatched activity datagram")
            if self.latest and value["elapsed_ns"] < self.latest["elapsed_ns"]:
                raise ValueError("regressing activity clock")
            activity = value["activity"]
            validate_activity(activity)
            completed, total = activity.get("operations_completed"), activity.get("operations_total")
            now = time.monotonic_ns()
            installation = activity["phase"] in ("staging", "applying")
            key = total
            if not installation or self.window and (key != self.window[-1][0] or completed < self.window[-1][2]):
                self.window.clear()
            if installation:
                self.window.append((key, now, completed))
            while len(self.window) > 2 and now-self.window[1][1] >= 30_000_000_000:
                self.window.popleft()
            duration = (now-self.window[0][1])/1e9 if self.window else 0
            delta = completed-self.window[0][2] if self.window else 0
            rate = delta/duration if installation and duration >= 30 and delta > 0 else None
            eta = max(0, total-completed)/rate if total is not None and rate else None
            estimate = dict(operations_per_second=rate, remaining_pass_seconds=eta,
                            scope="advisory current-pass installation operations only",
                            reason=None if eta is not None else "requires a stable total and 30 seconds of positive progress")
            self.sequence = value["sequence"]
            self.accepted += 1
            self.latest = dict(value, received_monotonic_ns=now, estimate=estimate)
            progress(activity=self.latest, activity_received_ns=now, activity_available=True)

    def _run(self):
        while not self.stop.is_set():
            try:
                data, _, flags, _ = self.receiver.recvmsg(16384)
                try:
                    self.accept(data, flags)
                except (ValueError, TypeError, KeyError) as error:
                    self.rejected += 1
                    if self.batch is not None:
                        self.batch.fail("rejected telemetry: " + str(error))
                    progress(activity_rejected=self.rejected)
            except socket.timeout:
                continue
            except OSError as error:
                if not self.stop.is_set():
                    self.error = str(error)[:512]
                    if self.batch is not None:
                        self.batch.fail("telemetry receiver failed: " + str(error))
                    progress(activity_error=self.error)
                return

    def snapshot(self):
        with self.lock:
            return dict(latest=self.latest, rejected=self.rejected, error=self.error,
                        accepted=self.accepted, health=self.health)

    def finish(self, health, timeout=0.25):
        if (not isinstance(health, dict) or set(health) != {"observations", "sent", "dropped", "error"}
                or not all(unsigned(health.get(key)) for key in ("observations", "sent", "dropped"))
                or health["sent"]+health["dropped"] > health["observations"]
                or health["error"] is not None and (not isinstance(health["error"], str) or len(health["error"]) > 4096)):
            raise ValueError("invalid terminal activity health")
        deadline = time.monotonic()+max(0, min(timeout, 0.25))
        while self.accepted < health["sent"] and time.monotonic() < deadline:
            time.sleep(min(0.01, max(0, deadline-time.monotonic())))
        with self.lock:
            self.health = dict(health, drain_complete=self.accepted == health["sent"])
            progress(activity_health=self.health)
        return self.snapshot()

    def close(self):
        self.stop.set()
        if self.thread:
            self.thread.join(timeout=2)
        self.sender.close()
        self.receiver.close()
        if self.thread and self.thread.is_alive():
            raise RuntimeError("activity receiver did not stop")


def process_record(pid):
    try:
        directory = Path(f"/proc/{pid}")
        fields = (directory / "stat").read_text().rsplit(")", 1)[1].split()
        record = {"pid": pid, "parent": int(fields[1]), "start": int(fields[19]),
                  "cpu_ns": (int(fields[11]) + int(fields[12])) * 1_000_000_000 // os.sysconf("SC_CLK_TCK"),
                  "rss": int(fields[21]) * os.sysconf("SC_PAGE_SIZE"), "vsize": int(fields[20]), "threads": int(fields[17])}
        try:
            record["io"] = {name: int(value) for name, value in
                            (line.split(":", 1) for line in (directory / "io").read_text().splitlines())}
        except (PermissionError, FileNotFoundError, ProcessLookupError):
            record["io"] = None
        return record
    except (FileNotFoundError, ProcessLookupError, PermissionError):
        return None


def descendants(pid):
    children = set()
    try:
        for task in Path(f"/proc/{pid}/task").iterdir():
            try:
                children.update(map(int, (task / "children").read_text().split()))
            except (FileNotFoundError, ProcessLookupError, PermissionError):
                pass
    except (FileNotFoundError, ProcessLookupError, PermissionError):
        pass
    return children


def child_role(pid, inherited):
    try:
        command = Path(f"/proc/{pid}/cmdline").read_bytes()
    except (FileNotFoundError, PermissionError, ProcessLookupError):
        return "descendant"
    if b"--internal-mount-worker" in command:
        return "worker"
    if b"firecracker" in command.split(b"\0")[0]:
        return "guest-vmm"
    if b"--endpoint" in command:
        return "endpoint"
    return "descendant" if inherited in ("probe", "coordinator", "daemon") else inherited


class Sampler:
    def __init__(self, pids, spool=None, *, worker_tracker=None):
        self.roots = {int(item["pid"]): item for item in pids}
        self.spool = spool
        self.worker_tracker = worker_tracker
        self.initial, self.latest, self.roles = {}, {}, {}
        self.peaks, self.spool_peak = {}, {"logical_bytes": 0, "allocated_bytes": 0}
        self.stop = threading.Event()
        self.samples, self.overhead_ns, self.error = 0, 0, None
        self.spool_samples, self.last_spool_ns = 0, None
        self.last_live_ns = None
        self.started = time.monotonic_ns()
        self._sample(initial=True)
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def _sample(self, initial=False, force_spool=False):
        started = time.thread_time_ns()
        pending = [(pid, item.get("role", "probe"), item.get("proc_starttime")) for pid, item in self.roots.items()]
        seen, current = set(), {}
        while pending:
            pid, role, expected = pending.pop()
            if pid in seen:
                continue
            seen.add(pid)
            record = process_record(pid)
            if record is None or expected is not None and record["start"] != int(expected):
                continue
            key = pid, record["start"]
            if self.worker_tracker is not None:
                self.worker_tracker.observe(record)
            if key not in self.initial:
                self.initial[key] = record if initial else dict(record, cpu_ns=0,
                    io={name: 0 for name in record["io"]} if record["io"] is not None else None)
            self.latest[key], self.roles[key] = record, role
            amount = current.setdefault(role, {"rss": 0, "vsize": 0})
            amount["rss"] += record["rss"]
            amount["vsize"] += record["vsize"]
            pending.extend((child, self.roots.get(child, {}).get("role", child_role(child, role)),
                            self.roots.get(child, {}).get("proc_starttime")) for child in descendants(pid))
        for role, values in current.items():
            peak = self.peaks.setdefault(role, {"rss": 0, "vsize": 0})
            for name, value in values.items():
                peak[name] = max(peak[name], value)
        if self.spool and (force_spool or self.last_spool_ns is None or
                           time.monotonic_ns() - self.last_spool_ns >= 5_000_000_000):
            values = storage_bytes(self.spool)
            for name, value in values.items():
                self.spool_peak[name] = max(self.spool_peak[name], value)
            self.last_spool_ns = time.monotonic_ns()
            self.spool_samples += 1
        self.samples += 1
        now = time.monotonic_ns()
        if self.last_live_ns is None or now-self.last_live_ns >= 5_000_000_000:
            progress(processes=self.summary(), processes_received_ns=now)
            if self.worker_tracker is not None:
                progress(worker_memory=self.worker_tracker.evidence())
            self.last_live_ns = now
        self.overhead_ns += time.thread_time_ns() - started

    def _run(self):
        try:
            while not self.stop.wait(0.02):
                self._sample()
        except Exception as error:
            self.error = str(error)

    def finish(self):
        self.stop.set()
        self.thread.join(timeout=10)
        if self.thread.is_alive():
            raise RuntimeError("process sampler failed to stop")
        self._sample(force_spool=True)
        return self.summary()

    def summary(self):
        roles = {}
        for key, last in self.latest.items():
            first, role = self.initial[key], self.roles[key]
            output = roles.setdefault(role, {"cpu_ns": 0, "io": {}, "io_complete": True,
                                            "peak_rss_bytes": self.peaks[role]["rss"],
                                            "peak_virtual_bytes": self.peaks[role]["vsize"]})
            output["cpu_ns"] += max(0, last["cpu_ns"] - first["cpu_ns"])
            if last["io"] is None or first["io"] is None:
                output["io_complete"] = False
                continue
            for name, value in last["io"].items():
                output["io"][name] = output["io"].get(name, 0) + max(0, value - first["io"].get(name, 0))
        for output in roles.values():
            if not output.pop("io_complete"):
                output["io"] = None
        return {"roles": roles, "samples": self.samples, "target_interval_ns": 20_000_000,
                "spool_peak": self.spool_peak if self.spool else None,
                "spool_interval_ns": 5_000_000_000, "spool_samples": self.spool_samples,
                "sampler_cpu_ns": self.overhead_ns, "error": self.error,
                "scope": "approximate sampled peaks; spool walks pause process sampling; short-lived unsampled work is unavailable"}
