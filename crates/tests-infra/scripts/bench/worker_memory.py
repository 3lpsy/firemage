"""Bounded evidence for the exact confined writers, collected by the existing sampler."""
import copy
import os
import re
import threading
import time
from pathlib import Path

SCHEMA = "worker-memory-v1"
ADDRESS_SPACE = 2 * 1024 ** 3
POLICY = {"address_space_bytes": [ADDRESS_SPACE, ADDRESS_SPACE],
          "open_files": [128, 128], "core_bytes": [0, 0], "no_new_privs": 1, "seccomp": 2}
COUNTERS = {"rss_bytes", "virtual_bytes", "threads", "kernel_peak_rss_bytes", "kernel_peak_virtual_bytes"}


def unsigned(value):
    return type(value) is int and 0 <= value < 1 << 64


def read_bounded(path):
    with path.open("rb") as stream:
        value = stream.read(65537)
    if len(value) > 65536:
        raise ValueError("worker process evidence exceeds 64 KiB")
    return value


def process_record(directory):
    fields = read_bounded(directory / "stat").decode().rsplit(")", 1)[1].split()
    return {"pid": int(directory.name), "start": int(fields[19]), "state": fields[0],
            "rss": int(fields[21]) * os.sysconf("SC_PAGE_SIZE"), "vsize": int(fields[20]), "threads": int(fields[17])}


def policy_and_peaks(directory, *, require_policy=True):
    status = dict(line.split(":", 1) for line in read_bounded(directory / "status").decode().splitlines())
    peaks = {}
    for name, key in (("VmPeak", "kernel_peak_virtual_bytes"), ("VmHWM", "kernel_peak_rss_bytes")):
        number, unit = status[name].split()
        if unit != "kB":
            raise ValueError("invalid worker memory unit")
        peaks[key] = int(number) * 1024
    if not require_policy:
        return None, peaks
    limits = read_bounded(directory / "limits").decode()
    policy = {"uid": int(status["Uid"].split()[1]), "no_new_privs": int(status["NoNewPrivs"]),
              "seccomp": int(status["Seccomp"])}
    for name, key, unit in (("Max address space", "address_space_bytes", "bytes"),
                            ("Max open files", "open_files", "files"), ("Max core file size", "core_bytes", "bytes")):
        match = re.search(r"^" + name + r"\s+(\d+)\s+(\d+)\s+" + unit + r"\s*$", limits, re.M)
        if match is None:
            raise ValueError("missing worker resource limit: " + name)
        policy[key] = [int(match[1]), int(match[2])]
    if policy["uid"] == 0 or any(policy[key] != value for key, value in POLICY.items()):
        raise ValueError("worker confinement differs from the required policy")
    return policy, peaks


class WriterTracker:
    def __init__(self, proc=Path("/proc")):
        self.proc, self.lock = Path(proc), threading.RLock()
        self.checked, self.writers, self.bound, self.reasons = {}, {}, [], []

    def fail(self, error):
        with self.lock:
            reason = str(error)[:256]
            if reason not in self.reasons and len(self.reasons) < 8:
                self.reasons.append(reason)

    def observe(self, record, *, force=False, ready=False):
        key = record["pid"], record["start"]
        with self.lock:
            try:
                directory = self.proc / str(key[0])
                now = time.monotonic_ns()
                if key not in self.checked or key not in self.writers and now-self.checked[key] >= 1_000_000_000:
                    if key not in self.checked and len(self.checked) >= 128:
                        raise ValueError("worker process discovery exceeded 128 identities")
                    command = read_bounded(directory / "cmdline").split(b"\0")
                    self.checked[key] = now
                    if command != [b"/worker", b"--internal-mount-worker", b""]:
                        return
                    if len(self.writers) >= 2:
                        raise ValueError("worker diagnostic observed an unexpected third writer")
                    self.writers[key] = {"pid": key[0], "proc_starttime": key[1], "policy": None,
                        "initial": None, "latest": None, "final": None, "peaks": dict.fromkeys(COUNTERS, 0),
                        "samples": 0, "exited": False}
                writer = self.writers.get(key)
                if writer is None or writer["final"] is not None:
                    return
                latest = writer["latest"]
                if force or latest is None or now-latest["observed_monotonic_ns"] >= 1_000_000_000:
                    # Exec precedes confinement; bind after ready establishes the policy and thread baseline.
                    policy, peaks = policy_and_peaks(directory, require_policy=ready or key in self.bound)
                    if process_record(directory)["start"] != key[1]:
                        raise ValueError("worker process identity changed while reading policy")
                    if writer["policy"] is not None and writer["policy"] != policy:
                        raise ValueError("worker confinement changed during the diagnostic")
                    writer["policy"] = policy
                    latest = dict(observed_monotonic_ns=now, rss_bytes=record["rss"],
                                  virtual_bytes=record["vsize"], threads=record["threads"], **peaks)
                    if any(not unsigned(value) for value in latest.values()):
                        raise ValueError("invalid worker memory observation")
                    writer["latest"] = latest
                    if policy is not None and writer["initial"] is None:
                        writer["initial"] = dict(latest)
                values = dict(latest, rss_bytes=record["rss"], virtual_bytes=record["vsize"], threads=record["threads"])
                for name in COUNTERS:
                    writer["peaks"][name] = max(writer["peaks"][name], values[name])
                writer["samples"] += 1
            except (FileNotFoundError, ProcessLookupError):
                if key in self.writers and self.writers[key]["final"] is None:
                    self.fail("confined writer disappeared before its final observation")
            except (OSError, ValueError, KeyError, IndexError) as error:
                self.fail(error)

    def bind(self):
        with self.lock:
            pending = [key for key, value in self.writers.items() if key not in self.bound and value["latest"]]
            if not pending and not self.reasons:
                return None
            if len(pending) != 1 or self.reasons:
                raise RuntimeError("cannot bind one evidenced confined writer: " + "; ".join(self.reasons))
            key = pending[0]
            record = process_record(self.proc / str(key[0]))
            if record["start"] != key[1] or record["state"] == "Z":
                raise RuntimeError("confined writer identity changed before admission")
            self.observe(record, force=True, ready=True)
            if self.reasons or self.writers[key]["initial"] is None:
                raise RuntimeError("cannot bind one evidenced confined writer: " + "; ".join(self.reasons))
            self.bound.append(key)
            return key

    def checkpoint(self, key):
        with self.lock:
            record = process_record(self.proc / str(key[0]))
            if record["start"] != key[1] or record["state"] == "Z":
                raise RuntimeError("confined writer exited before its final observation")
            self.observe(record, force=True)
            writer = self.writers[key]
            writer["final"] = copy.deepcopy(writer["latest"])

    def ensure_exited(self, key):
        with self.lock:
            try:
                record = process_record(self.proc / str(key[0]))
            except FileNotFoundError:
                record = None
            if record and record["start"] == key[1] and record["state"] != "Z":
                raise RuntimeError("confined writer exit was not confirmed")
            self.writers[key]["exited"] = True

    def evidence(self):
        with self.lock:
            return {"schema": SCHEMA, "status": "incomplete" if self.reasons else "collecting",
                    "writers": copy.deepcopy(list(self.writers.values())), "reasons": list(self.reasons),
                    "scope": "per-writer sampled peaks with kernel memory high-water marks"}

    def finish(self):
        value = self.evidence()
        value["status"] = "complete"
        try:
            validate_evidence(value, complete=True)
        except ValueError as error:
            self.fail(error)
            value = self.evidence()
        return value


def validate_evidence(value, *, complete=False):
    if (not isinstance(value, dict) or set(value) != {"schema", "status", "writers", "reasons", "scope"}
            or value["schema"] != SCHEMA or value["status"] not in ("collecting", "complete", "incomplete")
            or not isinstance(value["writers"], list) or len(value["writers"]) > 2
            or not isinstance(value["reasons"], list) or len(value["reasons"]) > 8
            or any(not isinstance(reason, str) or len(reason) > 256 for reason in value["reasons"])
            or value["scope"] != "per-writer sampled peaks with kernel memory high-water marks"):
        raise ValueError("invalid worker memory evidence")
    complete = complete or value["status"] == "complete"
    if complete and (value["status"] != "complete" or value["reasons"] or len(value["writers"]) != 2):
        raise ValueError("worker memory evidence is incomplete")
    identities = set()
    for writer in value["writers"]:
        if (not isinstance(writer, dict) or set(writer) != {"pid", "proc_starttime", "policy", "initial", "latest", "final", "peaks", "samples", "exited"}
                or not all(unsigned(writer[key]) for key in ("pid", "proc_starttime", "samples"))
                or writer["pid"] == 0 or type(writer["exited"]) is not bool):
            raise ValueError("invalid worker identity evidence")
        identity = writer["pid"], writer["proc_starttime"]
        if identity in identities:
            raise ValueError("duplicate confined worker identity")
        identities.add(identity)
        policy = writer["policy"]
        if policy is not None and (not isinstance(policy, dict) or set(policy) != set(POLICY) | {"uid"}
                or not unsigned(policy["uid"]) or policy["uid"] == 0
                or any(policy[key] != expected for key, expected in POLICY.items())
                or any(type(policy[key]) is not int for key in ("no_new_privs", "seccomp"))
                or any(not isinstance(policy[key], list) or any(type(number) is not int for number in policy[key])
                       for key in ("address_space_bytes", "open_files", "core_bytes"))):
            raise ValueError("worker evidence has the wrong confinement policy")
        peaks = writer["peaks"]
        if not isinstance(peaks, dict) or set(peaks) != COUNTERS or any(not unsigned(number) for number in peaks.values()):
            raise ValueError("invalid worker memory peaks")
        observations = [writer[key] for key in ("initial", "latest", "final")]
        for observation in observations:
            if observation is not None and (not isinstance(observation, dict)
                    or set(observation) != COUNTERS | {"observed_monotonic_ns"}
                    or any(not unsigned(number) for number in observation.values())
                    or any(observation[key] > peaks[key] for key in COUNTERS)):
                raise ValueError("invalid worker memory checkpoint")
        if complete and (policy is None or any(item is None for item in observations)
                or not writer["exited"] or writer["samples"] == 0
                or writer["initial"]["observed_monotonic_ns"] > writer["final"]["observed_monotonic_ns"]):
            raise ValueError("worker memory checkpoints or exit evidence are incomplete")
    if complete:
        first = value["writers"][0]
        if first["peaks"]["threads"] < first["initial"]["threads"] + 3:
            raise ValueError("three-helper increase was not observed; concurrency evidence is incomplete")


def validate_status(value, now=None):
    if (not isinstance(value, dict) or set(value) != {"schema", "scope", "attachment", "operation_id", "sequence",
            "observed_monotonic_ns", "state", "revision", "active_attachment", "activity", "error"}
            or type(value["schema"]) is not int or value["schema"] != 1 or value["scope"] != "current-worker-status"
            or value["attachment"] != "guest-0" or value["active_attachment"] not in (None, "guest-0")
            or not isinstance(value["operation_id"], str) or not 0 < len(value["operation_id"]) <= 128
            or any(not unsigned(value[key]) for key in ("sequence", "observed_monotonic_ns", "revision"))
            or value["sequence"] == 0 or now is not None and value["observed_monotonic_ns"] > now
            or value["state"] not in ("initial-active", "live", "retrying", "disconnected", "failed")
            or value["error"] is not None and (not isinstance(value["error"], str) or len(value["error"]) > 512)):
        raise ValueError("invalid worker status observation")
    activity = value["activity"]
    phases = {"preparing", "scanning-source", "scanning-guest", "planning", "staging", "applying", "committing", "complete"}
    if activity is not None:
        if not isinstance(activity, dict) or activity.get("phase") not in phases or value["active_attachment"] != "guest-0":
            raise ValueError("invalid active worker phase")
        for key, number in activity.items():
            if key not in ("phase", "metrics") and not (key == "operations_total" and number is None) and not unsigned(number):
                raise ValueError("invalid active worker counter")
        metrics = activity.get("metrics", {})
        if not isinstance(metrics, dict):
            raise ValueError("invalid worker metrics")
        for key, number in metrics.items():
            if key == "phase_ns":
                if not isinstance(number, dict) or set(number)-phases or any(not unsigned(item) for item in number.values()):
                    raise ValueError("invalid worker phase durations")
            elif not (key == "first_durable_effect_ns" and number is None) and not unsigned(number):
                raise ValueError("invalid worker metric")


def validate_result(detail):
    if (not isinstance(detail, dict) or detail.get("timing_schema") != "convergence-v1"
            or detail.get("oracle_status") != "passed" or detail.get("entries") != 81600
            or detail.get("payload_bytes") != 81920000 or not unsigned(detail.get("session_setup_ns"))):
        raise ValueError("worker diagnostic omitted the full SDK or strict oracle")
    validate_evidence(detail.get("worker_memory"), complete=True)
    samples = detail.get("samples")
    if not isinstance(samples, list) or len(samples) != 2:
        raise ValueError("worker diagnostic requires initial and reopened synchronization samples")
    for index, name in enumerate(("initial_convergence", "post_reopen_validation")):
        sample, phase = samples[index], detail.get(name, {})
        if (not isinstance(sample, dict) or not unsigned(sample.get("wall_ns"))
                or not isinstance(phase, dict) or phase.get("sample_indices") != [index]
                or phase.get("sync_wall_ns") != sample["wall_ns"]
                or any(not unsigned(phase.get(key)) for key in ("sync_wall_ns", "oracle_wall_ns", "total_wall_ns"))
                or phase["total_wall_ns"] < phase["sync_wall_ns"] + phase["oracle_wall_ns"]):
            raise ValueError("worker diagnostic has incomplete convergence timings")
        probe, resumed = sample.get("probe", {}), sample.get("resumed_passes")
        if (probe.get("ok") is not True or probe.get("result", {}).get("worker_result", {}).get("state") != "committed"
                or not isinstance(resumed, list) or len(resumed) > 63
                or any(item.get("result", {}).get("worker_result", {}).get("state") != "yielded" for item in resumed)):
            raise ValueError("worker diagnostic did not retain successful typed operation outcomes")
    if (detail.get("initial_sync_wall_ns") != samples[0]["wall_ns"]
            or not unsigned(detail["post_reopen_validation"].get("reopen_wall_ns"))
            or not isinstance(detail.get("processes"), dict) or detail["processes"].get("error") is not None
            or not unsigned(detail["processes"].get("samples")) or detail["processes"]["samples"] == 0):
        raise ValueError("worker diagnostic lacks valid reopen or process sampling evidence")
