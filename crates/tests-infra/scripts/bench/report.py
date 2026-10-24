"""Bounded, atomic benchmark evidence with paired raw timings and distributions."""
import contextlib
import json
import math
import os
from pathlib import Path
import statistics
import threading
import time
import uuid

MAX_REPORT = 7 * 1024 * 1024
_live = None
BATCH_SCHEMA = "batch-attribution-v1"
BATCH_LIMIT = 2 * 1024 * 1024
BATCH_PHASES = {"preflight_ns", "reserve_ns", "prepare_ns", "flush_ns", "publish_ns",
                "parent_finish_ns", "fallback_ns", "error_parent_ns"}
BATCH_COUNTS = {"started_batches", "finished_batches", "active_batches", "returned_success_batches",
                "prepared_batches", "single_slot_batches", "batch_wall_ns", "unattributed_wall_ns"}


def unsigned(value):
    return type(value) is int and 0 <= value < 1 << 64


def validate_batch_observation(value, now=None):
    keys = {"schema", "type", "role", "pid", "proc_starttime", "instance", "attachment", "sequence",
            "snapshot_start_ns", "dropped", "snapshot", "error"}
    if (not isinstance(value, dict) or set(value) != keys or type(value["schema"]) is not int
            or value["schema"] != 1 or value["type"] != "batch-timing"
            or value["role"] not in ("coordinator", "endpoint")
            or not all(unsigned(value[key]) for key in ("pid", "proc_starttime", "sequence", "snapshot_start_ns", "dropped"))
            or value["pid"] == 0 or value["sequence"] == 0 or value["dropped"] >= value["sequence"] or not isinstance(value["instance"], str)
            or now is not None and value["snapshot_start_ns"] > now):
        raise ValueError("invalid batch timing identity or clock")
    parsed = uuid.UUID(value["instance"])
    if str(parsed) != value["instance"] or parsed.version != 4:
        raise ValueError("invalid batch timing instance")
    attachment = value["attachment"]
    if (value["role"] == "coordinator" and attachment is not None or
            value["role"] == "endpoint" and (type(attachment) is not int or attachment != 0)):
        raise ValueError("batch timing attachment differs from its role")
    snapshot, error = value["snapshot"], value["error"]
    if error is not None:
        if snapshot is not None or not isinstance(error, str) or not 0 < len(error) <= 512:
            raise ValueError("invalid batch timing error")
        return
    schema = snapshot.get("schema") if isinstance(snapshot, dict) else None
    extra = {"admitted_lanes"} if schema == 2 else set()
    if (not isinstance(snapshot, dict) or set(snapshot) != BATCH_COUNTS | {
            "schema", "phases", "file_flushes", "admissions", "declared_batch_sizes", "saturated"} | extra
            or type(schema) is not int or schema not in (1, 2)
            or type(snapshot["saturated"]) is not bool
            or any(not unsigned(snapshot[key]) for key in BATCH_COUNTS)):
        raise ValueError("invalid batch timing snapshot")
    for name, fields in (("phases", BATCH_PHASES), ("file_flushes", {"calls", "returned_errors", "unwinds", "wall_ns_sum"}),
                         ("admissions", {"concurrent", "one_file", "busy", "spawn_failed"})):
        part = snapshot[name]
        if not isinstance(part, dict) or set(part) != fields or any(not unsigned(number) for number in part.values()):
            raise ValueError("invalid batch timing " + name)
    sizes = snapshot["declared_batch_sizes"]
    if not isinstance(sizes, list) or len(sizes) != 32 or any(not unsigned(number) for number in sizes):
        raise ValueError("invalid batch size histogram")
    if schema == 2:
        lanes = snapshot["admitted_lanes"]
        if not isinstance(lanes, list) or len(lanes) != 4 or any(not unsigned(number) for number in lanes):
            raise ValueError("invalid admitted lane histogram")
        if not snapshot["saturated"] and sum(lanes) != sum(snapshot["admissions"].values()):
            raise ValueError("inconsistent admitted lane totals")
    if not snapshot["saturated"] and (
            snapshot["started_batches"] - snapshot["finished_batches"] != snapshot["active_batches"]
            or sum(sizes) != snapshot["started_batches"]
            or sum(snapshot["phases"].values()) + snapshot["unattributed_wall_ns"] != snapshot["batch_wall_ns"]
            or snapshot["returned_success_batches"] > snapshot["finished_batches"]
            or snapshot["prepared_batches"] + snapshot["single_slot_batches"] > snapshot["finished_batches"]
            or sum(snapshot["admissions"].values()) > snapshot["prepared_batches"]
            or snapshot["file_flushes"]["returned_errors"] + snapshot["file_flushes"]["unwinds"] > snapshot["file_flushes"]["calls"]):
        raise ValueError("inconsistent batch timing totals")


def batch_counters(snapshot):
    return ([snapshot[key] for key in sorted(BATCH_COUNTS - {"active_batches"})] +
            [number for key in ("phases", "file_flushes", "admissions")
             for _, number in sorted(snapshot[key].items())] + snapshot["declared_batch_sizes"] +
            snapshot.get("admitted_lanes", []))


def validate_batch_live(value, now=None):
    if (not isinstance(value, dict) or set(value) != {"schema", "status", "processes", "reasons"}
            or value["schema"] != BATCH_SCHEMA or value["status"] not in ("collecting", "complete", "incomplete")
            or not isinstance(value["processes"], list) or len(value["processes"]) > 2
            or not isinstance(value["reasons"], list) or len(value["reasons"]) > 8
            or any(not isinstance(reason, str) or len(reason) > 256 for reason in value["reasons"])):
        raise ValueError("invalid live batch attribution")
    for observation in value["processes"]:
        validate_batch_observation(observation, now)


def validate_batch_evidence(value, mode, require_complete=False):
    if (not isinstance(value, dict) or set(value) != {"schema", "status", "reasons", "mode", "coordinator_pid", "instances", "checkpoints"}
            or value["schema"] != BATCH_SCHEMA or value["mode"] != mode or mode not in ("local", "protocol")
            or value["status"] not in ("complete", "incomplete") or not unsigned(value["coordinator_pid"])
            or not isinstance(value["instances"], dict) or not isinstance(value["checkpoints"], list)
            or len(value["instances"]) * 3 + len(value["checkpoints"]) > 2048
            or len(json.dumps(value, separators=(",", ":")).encode()) > BATCH_LIMIT):
        raise ValueError("invalid retained batch attribution")
    validate_batch_live(dict(schema=BATCH_SCHEMA, status=value["status"], processes=[], reasons=value["reasons"]))
    complete = value["status"] == "complete"
    if require_complete and not complete or complete and (value["reasons"] or not value["checkpoints"]):
        raise ValueError("batch attribution is incomplete")
    owners = set()
    for instance, stream in value["instances"].items():
        if not isinstance(stream, dict) or set(stream) != {"owned", "initial", "latest", "final", "retired"} or type(stream["retired"]) is not bool:
            raise ValueError("invalid batch process evidence")
        owned = stream["owned"]
        if not isinstance(owned, dict) or set(owned) != {"pid", "proc_starttime", "role", "attachment"}:
            raise ValueError("invalid batch ownership evidence")
        if (not unsigned(owned["pid"]) or not unsigned(owned["proc_starttime"])
                or owned["role"] not in ("coordinator", "endpoint")
                or owned["role"] == "coordinator" and owned["attachment"] is not None
                or owned["role"] == "endpoint" and (type(owned["attachment"]) is not int or owned["attachment"] != 0)):
            raise ValueError("invalid batch ownership identity")
        owner = owned["pid"], owned["proc_starttime"], owned["role"]
        if owner in owners:
            raise ValueError("batch process has multiple timing instances")
        owners.add(owner)
        for name in ("initial", "latest", "final"):
            observation = stream[name]
            if observation is None:
                if complete:
                    raise ValueError("batch process lacks initial or final evidence")
                continue
            validate_batch_observation(observation)
            if observation["instance"] != instance or any(observation[key] != number for key, number in owned.items()):
                raise ValueError("batch process differs from owned identity")
            snapshot = observation["snapshot"]
            if complete and (observation["error"] is not None or snapshot["saturated"]):
                raise ValueError("batch process has poisoned or saturated evidence")
            if complete and name == "initial" and any(batch_counters(snapshot) + [snapshot["active_batches"]]):
                raise ValueError("batch initial snapshot is not zero work")
            if complete and name == "final" and snapshot["active_batches"] != 0:
                raise ValueError("batch final snapshot still has active work")
        if complete:
            initial, final, latest = stream["initial"], stream["final"], stream["latest"]
            if (not initial["snapshot"]["schema"] == final["snapshot"]["schema"] == latest["snapshot"]["schema"]
                    or not initial["sequence"] <= final["sequence"] <= latest["sequence"]
                    or not initial["snapshot_start_ns"] <= final["snapshot_start_ns"] <= latest["snapshot_start_ns"]
                    or any(before > after for before, after in zip(batch_counters(final["snapshot"]), batch_counters(latest["snapshot"])))):
                raise ValueError("retained batch snapshots regress")
        if owned["role"] == "coordinator" and owned["pid"] != value["coordinator_pid"]:
            raise ValueError("batch coordinator differs from launched process")
    seen, requests = set(), set()
    for checkpoint in value["checkpoints"]:
        if (not isinstance(checkpoint, dict) or set(checkpoint) != {"request_id", "reply_received_ns", "observations"}
                or not isinstance(checkpoint["request_id"], str) or not 0 < len(checkpoint["request_id"]) <= 64
                or not unsigned(checkpoint["reply_received_ns"]) or not isinstance(checkpoint["observations"], list)):
            raise ValueError("invalid batch checkpoint")
        if checkpoint["request_id"] in requests:
            raise ValueError("duplicate batch request checkpoint")
        requests.add(checkpoint["request_id"])
        roles = []
        for qualified in checkpoint["observations"]:
            if (not isinstance(qualified, dict) or set(qualified) != {
                    "instance", "sequence", "snapshot_start_ns", "started_batches", "finished_batches", "active_batches"}
                    or qualified["instance"] not in value["instances"]
                    or any(not unsigned(number) for key, number in qualified.items() if key != "instance")):
                raise ValueError("invalid qualified batch checkpoint")
            stream = value["instances"][qualified["instance"]]
            initial, final = stream["initial"], stream["final"]
            if (qualified["active_batches"] != 0 or qualified["started_batches"] != qualified["finished_batches"]
                    or qualified["snapshot_start_ns"] < checkpoint["reply_received_ns"]
                    or qualified["sequence"] == 0
                    or initial is not None and (qualified["sequence"] < initial["sequence"]
                                               or qualified["snapshot_start_ns"] < initial["snapshot_start_ns"])
                    or final is None or qualified["sequence"] > final["sequence"]
                    or qualified["snapshot_start_ns"] > final["snapshot_start_ns"]
                    or final["snapshot"] is None or qualified["finished_batches"] > final["snapshot"]["finished_batches"]):
                raise ValueError("batch checkpoint lacks fresh retained terminal evidence")
            roles.append(stream["owned"]["role"])
            seen.add(qualified["instance"])
        if complete and sorted(roles) != (["coordinator", "endpoint"] if mode == "protocol" else ["coordinator"]):
            raise ValueError("batch checkpoint omitted an owned process")
    if complete and seen != set(value["instances"]):
        raise ValueError("batch process has no completed checkpoint")


def progress(stage=None, **fields):
    if _live is not None:
        _live.update(stage, **fields)


class LiveProgress:
    """A bounded heartbeat independent of a blocking probe or foreground oracle."""
    def __init__(self, path, **scope):
        global _live
        self.path, self.lock, self.stop = Path(path), threading.Lock(), threading.Event()
        self.started = self.stage_started = time.monotonic_ns()
        self.value = dict(schema=1, sequence=0, stage="setup", **scope)
        self.error = None
        self.sequence = 0
        _live = self
        self.write()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def update(self, stage=None, **fields):
        with self.lock:
            if stage == "generation":
                for key in ("activity", "activity_received_ns", "activity_age_ns", "activity_error", "activity_rejected", "activity_health",
                            "request_id", "attachment", "attempt", "processes", "processes_received_ns", "error", "batch_timing",
                            "worker_status", "worker_memory"):
                    self.value.pop(key, None)
            if stage is not None and stage != self.value["stage"]:
                self.stage_started = time.monotonic_ns()
                self.value["stage"] = stage
            self.value.update(fields)

    def write(self):
        with self.lock:
            now = time.monotonic_ns()
            self.sequence += 1
            value = dict(self.value, sequence=self.sequence, observed_monotonic_ns=now,
                         elapsed_ns=now-self.started, stage_elapsed_ns=now-self.stage_started)
            deadline = value.pop("deadline", None)
            value["remaining_seconds"] = max(0, deadline-time.monotonic()) if deadline else None
            if value.get("activity_received_ns"):
                value["activity_age_ns"] = now-value["activity_received_ns"]
        raw = json.dumps(value, separators=(",", ":"), sort_keys=True).encode()
        if len(raw) > 32768:
            raise ValueError("live benchmark evidence exceeds 32 KiB")
        temporary = self.path.with_suffix(".new")
        with temporary.open("wb") as stream:
            os.fchmod(stream.fileno(), 0o644)
            stream.write(raw)
        os.replace(temporary, self.path)

    def _run(self):
        try:
            while not self.stop.wait(5):
                self.write()
        except Exception as error:
            self.error = str(error)[:512]

    def close(self):
        global _live
        self.stop.set()
        self.thread.join(timeout=10)
        _live = None
        if self.thread.is_alive():
            raise RuntimeError("live evidence observer did not stop")
        if self.error:
            raise RuntimeError("live evidence observer failed: " + self.error)
        self.write()


def atomic_json(path, value):
    path = Path(path)
    data = json.dumps(value, separators=(",", ":"), sort_keys=True).encode()
    if len(data) > MAX_REPORT:
        raise RuntimeError("benchmark evidence exceeds the declared 7 MiB report budget")
    temporary = path.with_suffix(path.suffix + ".new")
    with temporary.open("wb") as output:
        output.write(data)
        output.flush()
        os.fsync(output.fileno())
    os.replace(temporary, path)


def distribution(values):
    values = sorted(value for value in values if value is not None)
    if not values:
        return None
    return {"count": len(values), "median": statistics.median(values),
            "p95": values[max(0, math.ceil(len(values) * 0.95) - 1)],
            "minimum": values[0], "maximum": values[-1],
            "stdev": statistics.stdev(values) if len(values) > 1 else None}


def compact(result):
    # Repeated status snapshots are observations, not additional completed operations.
    result.pop("final_status", None)
    result.pop("config", None)
    result.pop("hello", None)
    return result


def completed_diagnostics(result):
    # Fixed keys and u64 scalars keep this metadata below 2 KiB without raw duplication.
    valid = lambda value: type(value) is int and 0 <= value <= (1 << 64) - 1
    detail = {name: result[name] for name in
              ("generation_ns", "initial_sync_wall_ns", "first_correct_visibility_ns")
              if valid(result.get(name))}
    for name in ("initial_convergence", "final_convergence", "conflict_convergence",
                 "recovery_convergence", "post_reopen_validation"):
        fields = ("sync_wall_ns", "oracle_wall_ns",
                  "reopen_wall_ns" if name == "post_reopen_validation" else "total_wall_ns")
        phase = result.get(name)
        if isinstance(phase, dict) and all(valid(phase.get(field)) for field in fields):
            detail[name] = {field: phase[field] for field in fields}
    return dict(schema="completed-phases-v1", scope="diagnostic only", **detail) if detail else {}


@contextlib.contextmanager
def retain_diagnostics(result):
    try:
        yield
    except BaseException as error:
        detail = completed_diagnostics(result)
        if detail:
            error.benchmark_diagnostics = detail
        if "batch_attribution" in result:
            error.benchmark_attribution = result["batch_attribution"]
        if "worker_memory" in result:
            error.benchmark_worker_memory = result["worker_memory"]
            if not hasattr(error, "benchmark_samples"):
                error.benchmark_samples = result.get("samples", [])
        raise


def completion_line(record):
    line = (f"Benchmark completed {record['case']}: {record['revision']}, "
            f"{'diagnostic iteration' if record.get('scope') == 'diagnostic' else 'pair'} {record['pair'] + 1}: {record['status']} "
            f"in {record['case_elapsed_ns'] / 1_000_000_000:.1f}s including cleanup")
    error = record.get("cleanup_error") or record.get("error")
    if error:
        line += " error=" + json.dumps(str(error)[:160], ensure_ascii=True)
    return line


def duration(value):
    if type(value) is not int or value < 0:
        raise ValueError("timing duration must be a nonnegative integer")
    return value


def indexed_walls(detail, indices):
    samples = detail["samples"]
    if not isinstance(indices, list) or not indices or any(
        type(index) is not int or not 0 <= index < len(samples) for index in indices
    ) or len(indices) != len(set(indices)):
        raise ValueError("timing phase requires distinct valid raw sample indices")
    return [duration(samples[index]["wall_ns"]) for index in indices]


def phase_wall(detail, phase):
    measured = sum(indexed_walls(detail, phase["sample_indices"]))
    if duration(phase["sync_wall_ns"]) != measured:
        raise ValueError("timing phase disagrees with its raw samples")
    duration(phase["oracle_wall_ns"])
    return measured


def convergence_values(record):
    detail = record["result"]
    if detail["timing_schema"] != "convergence-v1":
        raise ValueError("unknown benchmark timing schema")
    duration(detail["initial_sync_wall_ns"])
    phase_wall(detail, detail["post_reopen_validation"])
    duration(detail["post_reopen_validation"]["reopen_wall_ns"])
    if record["family"] == "idle":
        return indexed_walls(detail, detail["idle_sample_indices"])
    if record["case"] == "objects-warm":
        return indexed_walls(detail, detail["warm_sample_indices"])
    if record["family"] == "sharing":
        values = [duration(sample["tiny_operation_ns"]) for sample in detail["samples"]
                  if "tiny_operation_ns" in sample]
        if not values:
            raise ValueError("sharing timing requires its tiny operation")
        return values
    if record["family"] == "interactive":
        edits = detail["interactive_samples"]
        if not edits:
            raise ValueError("interactive timing requires its edits")
        return [phase_wall(detail, edit["initial_convergence"]) for edit in edits]
    phase = "initial_convergence"
    if record["family"] == "conflict":
        phase = "conflict_convergence"
    elif record["family"] == "recovery" or record["case"] in ("objects-revoke", "objects-failed-completion"):
        phase = "recovery_convergence"
    return [phase_wall(detail, detail[phase])]


def summarize(records):
    grouped = {}
    for record in records:
        if (record["status"] != "passed" or record["revision"] == "instrumented-candidate"
                or record.get("scope") == "diagnostic"):
            continue
        key = record["case"]
        values = grouped.setdefault(key, {}).setdefault(record["revision"], [])
        detail = record["result"]
        if "timing_schema" in detail:
            values.extend(convergence_values(record))
        elif "idle_samples" in detail:
            values.extend(sample["wall_ns"] for sample in detail["idle_samples"])
        elif record["case"] == "objects-warm":
            values.extend(sample["wall_ns"] for sample in detail["samples"][1:-1])
        elif record["family"] == "sharing":
            values.extend(sample["tiny_operation_ns"] for sample in detail.get("samples", []) if "tiny_operation_ns" in sample)
        elif "interactive_samples" in detail:
            values.extend(sample["wall_ns"] for sample in detail["interactive_samples"])
        elif detail.get("samples") and "wall_ns" in detail["samples"][0]:
            values.append(detail["samples"][0]["wall_ns"])
    return {case: {revision: distribution(values) for revision, values in revisions.items()}
            for case, revisions in grouped.items()}
