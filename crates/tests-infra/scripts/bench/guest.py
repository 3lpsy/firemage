"""Narrow embedded real-guest benchmark, with no network devices or external fixtures."""
import concurrent.futures
import json
import os
from pathlib import Path
import socket
import signal
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from contract import bundle_manifest, cleanup_phase, digest, ensure_running, interrupted, stop_signal
from fixtures import tree, write_file
from guest_fixture import GuestFixture, wait_for
from metrics import Sampler
from report import atomic_json, distribution

WORKLOAD = r'''set -eu
if { printf forbidden > /workspace/forbidden; } 2>/tmp/readonly-error; then
    echo BENCH_READ_ONLY_FAILED
    exit 1
fi
grep -q 'Read-only file system' /tmp/readonly-error
echo BENCH_READ_ONLY_OK
last=''
ping=''
while :; do
    request=$(cat /control/ping 2>/dev/null || true)
    if [ -n "$request" ] && [ "$request" != "$ping" ]; then
        printf '%s' "$request" >/out/ping
        ping=$request
    fi
    token=$(cat /control/request 2>/dev/null || true)
    if [ -n "$token" ] && [ "$token" != "$last" ]; then
        if (cd /workspace && sha256sum -c /control/expected.sha256 >/dev/null 2>&1); then
            (cd /workspace && find . -type f | sed 's,^./,,' | sort) >/tmp/actual-paths
            cut -c67- /control/expected.sha256 | sort >/tmp/expected-paths
            if cmp -s /tmp/actual-paths /tmp/expected-paths; then
                printf '%s' "$token" >/out/current
                sync
                printf 'BENCH_VERIFIED_%s\n' "$token"
                last=$token
            fi
        fi
    fi
    if [ -n "$last" ] && [ "$(cat /out/current)" != "$last" ]; then
        echo BENCH_HOST_WRITE_REACHED_GUEST
        exit 1
    fi
    sleep 0.1
done
'''


def control(fixture, source, directory, token):
    lines = [f"{digest(path)}  {path.relative_to(source).as_posix()}\n"
             for path in sorted(source.rglob("*")) if path.is_file()]
    temporary = directory / ".next"
    temporary.write_text("".join(lines))
    os.chown(temporary, fixture.uid_base, fixture.uid_base)
    temporary.replace(directory / "expected.sha256")
    (directory / "request").write_text(token)
    fixture.own(directory)


def await_marker(fixture, vms, token, before=None):
    marker = "BENCH_VERIFIED_" + token
    before = before or {vm: 0 for vm in vms}
    def verified():
        logs = {vm: fixture.console(vm) for vm in vms}
        if any("BENCH_READ_ONLY_FAILED" in text or "BENCH_HOST_WRITE_REACHED_GUEST" in text for text in logs.values()):
            raise AssertionError("real guest violated mount destination protection or authority")
        return all(text.splitlines().count(marker) > before[vm] for vm, text in logs.items())
    wait_for(verified, 180)


def main():
    for number in (signal.SIGTERM, signal.SIGINT):
        signal.signal(number, interrupted)
    bundle = Path(os.environ["FIREMAGE_BENCH_BUNDLE"]).resolve(strict=True)
    manifest = bundle_manifest(bundle)
    if sorted(name for _, name in socket.if_nameindex()) != ["lo"]:
        raise RuntimeError("guest benchmark requires the runner's private loopback-only namespace")
    binary = Path(os.environ["FIREMAGE_TEST_BINARY"])
    helper = Path(os.environ["FIREMAGE_GUEST_BIN_PATH"])
    if binary.resolve() != bundle / "firemage" or helper.resolve() != bundle / "firemage-guest":
        raise RuntimeError("guest benchmark binaries differ from the verified bundle")
    fixtures = Path(os.environ["FIREMAGE_TEST_FIXTURES"])
    results = Path(os.environ["FIREMAGE_CI_RESULTS_DIR"])
    output = {"schema": 1, "mode": "real-firecracker", "status": "failed", "cases": []}
    try:
        with GuestFixture(binary, helper, fixtures, results) as fixture:
            source_id, source = fixture.mount("bench-input")
            control_id, commands = fixture.mount("bench-control")
            tree(source, 512, 64 * 1024)
            fixture.own(source)
            control(fixture, source, commands, "cold")
            vms, outputs = [], []
            for index in range(2):
                output_id, directory = fixture.mount(f"bench-output-{index}")
                outputs.append(directory)
                mounts = [{"mount_id": source_id, "guest_path": "/workspace", "startup": "blocking",
                           "direction": "host-to-vm", "read_only": True},
                          {"mount_id": control_id, "guest_path": "/control", "startup": "blocking",
                           "direction": "host-to-vm", "read_only": True},
                          {"mount_id": output_id, "guest_path": "/out", "startup": "blocking",
                           "direction": "vm-to-host", "read_only": True}]
                vms.append(fixture.define(f"mount-bench-{index}", WORKLOAD, mounts))
            sampler = Sampler([{"pid": fixture.server.pid, "role": "daemon"}], fixture.data)
            started = time.monotonic_ns()
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                futures = [pool.submit(fixture.action, vm, "start") for vm in vms]
                while not all(future.done() for future in futures):
                    fixture.request("GET", "/v1/vms?limit=10")
                    time.sleep(0.1)
                for future in futures:
                    if future.result()["state"] != "running":
                        raise AssertionError("real benchmark guest did not start")
            await_marker(fixture, vms, "cold")
            output["cases"].append({"name": "guest-cold", "wall_ns": time.monotonic_ns() - started,
                                    "processes": sampler.finish(), "payload_bytes": 32 * 1024 * 1024})
            samples = []
            for ordinal in range(20):
                write_file(source / f"d0000/f{ordinal:06}", 4096, 200000 + ordinal)
                started = time.monotonic_ns()
                token = f"edit-{ordinal}"
                control(fixture, source, commands, token)
                await_marker(fixture, vms, token)
                samples.append(time.monotonic_ns() - started)
            output["cases"].append({"name": "guest-interactive", "samples_ns": samples,
                                    "latency": distribution(samples),
                                    "scope": "edit completion to guest verified marker, includes controller manifest hashing and publication"})
            write_file(source / "bulk-added", 64 * 1024 * 1024, 300000)
            fixture.own(source)
            def pending_bulk():
                status = fixture.request("GET", f"/v1/mounts/{source_id}/status") or {}
                activity = status.get("activity") or {}
                if (status.get("active_attachment") in vms and
                    activity.get("phase") in ("staging", "applying") and
                    activity.get("metrics", {}).get("staging_bytes_total", 0) >= 64 * 1024 * 1024 and
                    activity.get("operations_completed", 0) < (activity.get("operations_total") or 0)):
                    return status
                return None
            pending = wait_for(pending_bulk, 30)
            observed_pending_ns = time.monotonic_ns()
            started = time.monotonic_ns()
            (commands / "ping").write_text("tiny-during-bulk")
            fixture.own(commands)
            wait_for(lambda: all((directory / "ping").exists() and
                (directory / "ping").read_text() == "tiny-during-bulk" for directory in outputs))
            tiny_ns = time.monotonic_ns() - started
            overlap = fixture.request("GET", f"/v1/mounts/{source_id}/status")
            control(fixture, source, commands, "sharing")
            await_marker(fixture, vms, "sharing")
            output["cases"].append({"name": "guest-sharing", "attachments": 2,
                                    "wall_ns": time.monotonic_ns() - started,
                                    "tiny_roundtrip_ns": tiny_ns, "bulk_status_at_tiny_completion": overlap,
                                    "bulk_status_before_tiny": pending,
                                    "pending_observation_to_tiny_start_ns": started - observed_pending_ns,
                                    "tiny_scope": "independent control inbound and output outbound mounts; shared input bulk observed pending immediately before ping; continuous overlap is not established"})
            for directory in outputs:
                (directory / "current").write_text("forbidden-host-edit")
            wait_for(lambda: all((directory / "current").read_text() == "sharing" for directory in outputs))
            if any("BENCH_HOST_WRITE_REACHED_GUEST" in fixture.console(vm) for vm in vms):
                raise AssertionError("guest-to-host mount imported a host edit")
            output["cases"].append({"name": "guest-outbound-authority", "status": "passed"})
            first = vms[0]
            before = {first: fixture.console(first).splitlines().count("BENCH_VERIFIED_sharing")}
            fixture.action(first, "stop")
            started = time.monotonic_ns()
            fixture.action(first, "start")
            await_marker(fixture, [first], "sharing", before)
            output["cases"].append({"name": "guest-restart", "wall_ns": time.monotonic_ns() - started})
            if fixture.console(first).splitlines().count("BENCH_READ_ONLY_OK") < 2:
                raise AssertionError("read-only enforcement was not verified after a fresh guest boot")
            output["cases"].append({"name": "guest-read-only", "status": "passed"})
            output["api_samples"] = fixture.api_samples
            output["api_latency"] = distribution([item["wall_ns"] for item in fixture.api_samples
                                                   if item["method"] == "GET"])
        ensure_running()
        output["status"] = "passed"
    except BaseException as error:
        output["error"] = str(error)
        raise
    finally:
        with cleanup_phase():
            if stop_signal() is not None:
                output.update(status="failed", stop_signal=stop_signal())
            atomic_json(results / "guest-performance.json", output)
        if stop_signal() is not None and output["status"] != "failed":
            output.update(status="failed", stop_signal=stop_signal())
            atomic_json(results / "guest-performance.json", output)
    ensure_running()


if __name__ == "__main__":
    main()
