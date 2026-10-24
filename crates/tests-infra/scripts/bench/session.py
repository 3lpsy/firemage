"""One supervised production probe session with bounded JSON-lines transport."""
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import threading
import time

from contract import (StopRequested, Unsupported, clean_environment, cleanup_phase,
                      ensure_running, json_line, stop_group)
from metrics import ActivityReceiver, Sampler
from report import progress

SESSION_UID = 1900000000


def remaining_seconds(deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError("operation exhausted its original deadline")
    return remaining


class SyncFailure(RuntimeError):
    def __init__(self, sample):
        self.sample = sample
        super().__init__(sample.get("controller_error") or sample["probe"].get("error", "synchronization failed"))


def session_identity(root):
    for directory, dirs, files in os.walk(root, followlinks=False):
        os.chown(directory, SESSION_UID, SESSION_UID, follow_symlinks=False)
        for name in [*dirs, *files]:
            os.chown(Path(directory) / name, SESSION_UID, SESSION_UID, follow_symlinks=False)


def drop_identity():
    os.setgroups([])
    os.setgid(SESSION_UID)
    os.setuid(SESSION_UID)


class Session:
    def __init__(self, binary, config, log, *, live_activity=False, deadline=None):
        ensure_running()
        self.config = config = dict(config)
        self.deadline = deadline
        batch_mode = config["mode"] if config.get("batch_timing") else None
        self.activity = ActivityReceiver(batch_mode) if live_activity else None
        self.batch = self.activity.batch if self.activity is not None and batch_mode is not None else None
        self.process, self.log, self.log_thread = None, None, None
        self.sequence, self.buffer = 0, bytearray()
        self.operations, self.samples, self.closed = {}, [], False
        try:
            if self.activity:
                config["activity_fd"] = self.activity.sender.fileno()
            self.root = Path(config["root"])
            self.path = self.root / "session.json"
            self.path.write_text(json.dumps(config))
            if os.geteuid() == 0:
                session_identity(self.root)
            self.log = open(log, "wb")
            identity = dict(user=SESSION_UID, group=SESSION_UID, extra_groups=()) if os.geteuid() == 0 else {}
            self.process = subprocess.Popen([str(binary), "--session", str(self.path)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                env=clean_environment(), start_new_session=True, bufsize=0,
                pass_fds=(self.activity.sender.fileno(),) if self.activity else (), **identity)
            if self.activity:
                self.activity.sender.close()
                self.activity.start()
            self.log_thread = threading.Thread(target=self._stderr, daemon=True)
            self.log_thread.start()
            self.hello = self._line(min(30, remaining_seconds(deadline)) if deadline is not None else 30)
            if self.hello.get("schema") != 1:
                raise ValueError(f"unsupported probe greeting: {self.hello}")
            self.capabilities = set(self.hello.get("capabilities", []))
            if self.batch is not None:
                self.require("live-activity")
                if not self.capabilities.intersection({"batch-timing-v1", "batch-timing-v2"}):
                    raise ValueError("probe lacks supported batch timing capability")
                self.batch.bind(self.hello.get("pids"), self.process.pid)
                self.batch.wait_initial(min(3, remaining_seconds(self.deadline)) if self.deadline is not None else 3)
        except BaseException:
            if self.process is not None:
                self.close()
            else:
                if self.activity:
                    self.activity.close()
                if self.log:
                    self.log.close()
            raise

    def _stderr(self):
        retained = 0
        while data := self.process.stderr.read(65536):
            piece = data[:max(0, 8 * 1024 * 1024 - retained)]
            self.log.write(piece)
            retained += len(piece)

    def _line(self, timeout):
        deadline = time.monotonic() + timeout
        while b"\n" not in self.buffer:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("probe response deadline exceeded")
            if not select.select([self.process.stdout], [], [], min(remaining, 1))[0]:
                continue
            data = os.read(self.process.stdout.fileno(), 65536)
            if not data:
                raise RuntimeError(f"probe exited without response: {self.process.poll()}")
            self.buffer.extend(data)
            if len(self.buffer) > 4 * 1024 * 1024:
                raise ValueError("probe JSON line exceeds 4 MiB")
        line, _, remaining = self.buffer.partition(b"\n")
        self.buffer = bytearray(remaining)
        return json_line(line + b"\n")

    def request(self, command, *, allow_error=False, timeout=600, **arguments):
        request_deadline = time.monotonic()+timeout
        batch = getattr(self, "batch", None)
        self.sequence += 1
        identity = str(self.sequence)
        payload = json.dumps(dict(arguments, command=command, id=identity)).encode() + b"\n"
        if len(payload) > 65536:
            raise ValueError("oversized probe command")
        if command == "sync":
            if getattr(self, "activity", None):
                self.activity.begin(identity, arguments.get("attachment", 0))
            else:
                progress(activity_available=False, activity=None,
                         activity_reason="detailed probe telemetry not enabled")
            progress("sync", request_id=identity)
        request_started = time.monotonic_ns()
        self.process.stdin.write(payload)
        result = self._line(timeout)
        reply_received_ns = time.monotonic_ns()
        if result.get("id") != identity or not isinstance(result.get("ok"), bool):
            raise ValueError("invalid probe response identity or outcome")
        if not result["ok"] and not allow_error:
            raise RuntimeError(result.get("error", "probe operation failed"))
        if command == "sync" and getattr(self, "activity", None) and result["ok"]:
            reply = result["result"]
            if batch is not None:
                reply.update(request_wall_ns=reply_received_ns-request_started, observer_wait_ns=0, batch_checkpoint=None)
            try:
                reply["activity_observation"] = self.activity.finish(reply.get("live_activity"), request_deadline-time.monotonic())
                if batch is not None:
                    reply["batch_checkpoint"] = batch.checkpoint(identity, reply_received_ns, request_deadline-time.monotonic())
            except BaseException as error:
                if batch is not None:
                    batch.fail("terminal observation interrupted after reply")
                    error.batch_sync_reply = reply
                raise
            finally:
                if batch is not None:
                    reply["observer_wait_ns"] = time.monotonic_ns() - reply_received_ns
        return result

    def require(self, *features):
        missing = set(features) - self.capabilities
        if missing:
            raise Unsupported("required probe capabilities unavailable: " + ", ".join(sorted(missing)))

    def pids(self):
        timeout = min(30, remaining_seconds(self.deadline)) if getattr(self, "deadline", None) is not None else 30
        value = self.request("status", timeout=timeout)["result"]
        pids = value.get("pids", self.hello.get("pids", [{"pid": self.process.pid, "role": "probe"}]))
        if getattr(self, "batch", None) is not None:
            self.batch.bind(pids, self.process.pid)
        return pids

    def measured(self, command="sync", *, on_start=None, **arguments):
        ensure_running()
        allow_error = arguments.pop("allow_error", False)
        sampler = Sampler(self.pids(), self.root / "state")
        started = time.monotonic_ns()
        controller_error = None
        stopped = None
        start_error = None
        reconnects = []
        passes = []
        response = {"ok": False, "error": "synchronization did not return an outcome"}
        try:
            deadline = time.monotonic() + arguments.get("timeout_ms", 600000) / 1000
            if getattr(self, "deadline", None) is not None:
                deadline = min(deadline, self.deadline)
            try:
                if on_start is not None:
                    on_start(started)
            except BaseException as error:
                start_error = error
                raise
            while len(passes) < 64:
                progress(attempt=len(passes)+1)
                arguments["timeout_ms"] = max(1, int(remaining_seconds(deadline) * 1000))
                if self.config["mode"] == "worker":
                    arguments["timeout_ms"] = min(arguments["timeout_ms"], 300000)
                response = self.request(command, timeout=remaining_seconds(deadline), **arguments)["result"]
                if getattr(self, "activity", None):
                    response["activity_observation"] = self.activity.snapshot()
                passes.append(response)
                yielded = response.get("result", {}).get("worker_result", {}).get("state") == "yielded"
                resumable = yielded or response.get("interruption") in ("budget-exhausted", "yielded")
                if not resumable or allow_error:
                    break
                if time.monotonic() >= deadline:
                    controller_error = "resumed synchronization exhausted its original deadline"
                    break
                if response.get("reconnect_required"):
                    reconnect_started = time.monotonic_ns()
                    if getattr(self, "batch", None) is not None:
                        self.batch.rebind()
                    self.request("reconnect", attachment=arguments.get("attachment", 0),
                                 timeout=remaining_seconds(deadline))
                    if getattr(self, "batch", None) is not None:
                        owned = self.request("status", timeout=remaining_seconds(deadline))["result"].get("pids")
                        self.batch.bind(owned, self.process.pid)
                        self.batch.wait_initial(remaining_seconds(deadline))
                    reconnects.append({"attachment": arguments.get("attachment", 0),
                                       "wall_ns": time.monotonic_ns() - reconnect_started})
                    if time.monotonic() >= deadline:
                        controller_error = "endpoint reconnect exhausted the original synchronization deadline"
                        break
            if len(passes) == 64 and not response.get("ok") and not allow_error:
                controller_error = "resumed synchronization exhausted its 64-pass bound"
        except StopRequested as error:
            stopped = error
            controller_error = str(error)
            response = getattr(error, "batch_sync_reply", {"ok": False, "error": controller_error})
            passes.append(response)
        except Exception as error:
            controller_error = f"{type(error).__name__}: {error}"
            response = getattr(error, "batch_sync_reply", {"ok": False, "error": controller_error})
            passes.append(response)
        finally:
            if (controller_error or stopped is not None) and getattr(self, "batch", None) is not None:
                self.batch.fail("sync did not complete its timing boundary: " + str(controller_error))
            elapsed = time.monotonic_ns() - started
            with cleanup_phase(check_case=False):
                sampled = sampler.finish()
        sample = {"wall_ns": elapsed, "processes": sampled, "probe": response,
                  "resumed_passes": passes[:-1], "reconnects": reconnects}
        if getattr(self, "activity", None):
            sample["activity_observation"] = self.activity.snapshot()
        if controller_error:
            sample["controller_error"] = controller_error
        self.samples.append(sample)
        if stopped is not None:
            stopped.sample = sample
            raise stopped
        try:
            ensure_running()
        except (StopRequested, TimeoutError) as error:
            error.sample = sample
            raise
        if start_error is not None:
            start_error.sample = sample
            raise start_error
        if (controller_error and getattr(self, "batch", None) is not None) or (not response.get("ok") and not allow_error):
            raise SyncFailure(sample)
        return sample

    def start(self, attachment=0, **arguments):
        ensure_running()
        timeout_ms = min(arguments.pop("timeout_ms", 300000), 300000)
        read_timeout = arguments.pop("timeout", timeout_ms / 1000)
        operation = self.request("start", attachment=attachment, timeout_ms=timeout_ms,
                                 timeout=read_timeout, **arguments)["result"]["operation_id"]
        self.operations[operation] = attachment
        return operation

    def wait(self, operation, timeout=600):
        deadline = time.monotonic() + timeout
        attachment = self.operations[operation]
        passes = []
        while time.monotonic() < deadline:
            ensure_running()
            value = self.request("poll", operation_id=operation, timeout=remaining_seconds(deadline))["result"]
            if value.get("done"):
                outcome = value["outcome"]
                self.request("acknowledge", operation_id=operation, timeout=remaining_seconds(deadline))
                self.operations.pop(operation, None)
                passes.append(outcome)
                if outcome.get("result", {}).get("worker_result", {}).get("state") == "yielded":
                    remaining = remaining_seconds(deadline)
                    operation = self.start(attachment, timeout_ms=max(1, int(remaining * 1000)), timeout=remaining)
                    continue
                if not outcome["ok"]:
                    raise RuntimeError(outcome.get("error", "asynchronous synchronization failed"))
                return {"outcome": outcome, "yielded_passes": passes[:-1]}
            time.sleep(min(0.02, remaining_seconds(deadline)))
        raise TimeoutError("asynchronous operation deadline exceeded")

    def close(self):
        if self.closed:
            return
        with cleanup_phase():
            self.closed = True
            try:
                try:
                    if self.process.poll() is None:
                        try:
                            self.request("shutdown", timeout=10)
                        except Exception:
                            pass
                finally:
                    stop_group(self.process)
                for stream in (self.process.stdin, self.process.stdout):
                    stream.close()
                if self.log_thread:
                    self.log_thread.join(timeout=10)
                self.process.stderr.close()
                if self.log:
                    self.log.close()
            finally:
                if getattr(self, "activity", None):
                    earlier = sys.exception()
                    try:
                        self.activity.close()
                    except Exception as error:
                        if earlier is None:
                            raise
                        earlier.add_note("Activity receiver cleanup also failed: "+str(error)[:512])

    def __enter__(self):
        return self

    def __exit__(self, _kind, error, _traceback):
        earlier = getattr(error, "benchmark_samples", [])
        if error is not None:
            error.benchmark_samples = [*earlier, *self.samples]
        try:
            self.close()
        except Exception as cleanup_error:
            cleanup_error.benchmark_samples = [*earlier, *self.samples]
            raise
