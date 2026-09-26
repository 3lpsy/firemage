"""Daemonless `firemage direct` acceptance: jailed Job runs from a manifest, repeated runs,
run-scoped reads, Ctrl-C on a Persistent VM, a monitored run, and dispose. CI only (root, KVM, real guests)."""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time

from .harness import wait_for
from .security import cleanup_cgroup

JOB_SCRIPT = """set -eu
printf '%s\\n' "${MARKER:-none}" > /firemage/output/result
[ -z "${PROBE:-}" ] || timeout 3 nslookup example.test 8.8.8.8 >/dev/null 2>&1 || true
exit 7
"""
PERSISTENT_SCRIPT = """set -eu
printf 'FIREMAGE_DIRECT_READY\\n'
sleep 600
"""


def _run(harness, args, env=None, check=True, **kwargs):
    command = [str(harness.binary), "direct", "-d", str(harness.direct_dir)] + [str(a) for a in args]
    environment = dict(harness.env)
    environment.update(env or {})
    try:
        result = subprocess.run(command, env=environment, capture_output=True, text=True, timeout=600, **kwargs)
    except subprocess.TimeoutExpired as error:
        print(f"direct {args} timed out\n--- stdout\n{error.stdout or ''}\n--- stderr\n{error.stderr or ''}", flush=True)
        raise
    if check:
        assert result.returncode == 0, f"{args} failed ({result.returncode}): {result.stdout}{result.stderr}"
    return result


def _manifest(harness, root):
    root.mkdir()
    (root / "kernels").mkdir()
    (root / "vms").mkdir()
    (root / "kernels" / "kernel").write_bytes((harness.kernel_dir / "kernel").read_bytes())
    for name, kind, script in (("job", "job", JOB_SCRIPT), ("persistent", "persistent", PERSISTENT_SCRIPT)):
        doc = f"""version = 1
kernel_alias = "linux"
[vm]
name = "{name}"
kind = "{kind}"
security = {{ mode = "jailed" }}
boot_args = "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init"
memory_mib = 128
rootfs = {{ kind = "local", path = "{harness.rootfs}" }}
network = {{ network = "ci", address = "10.77.9.{2 if kind == 'job' else 3}", mac = "02:00:00:00:09:0{2 if kind == 'job' else 3}" }}
files = [{{ path = "run.sh", content = {json.dumps(script)} }}]
"""
        (root / "vms" / f"{name}.toml").write_text(doc)
    (root / "network.toml").write_text('name = "ci"\nsubnet = "10.77.9.0/29"\ngateway = "10.77.9.1"\npolicy = { mode = "firemage-only" }\n')
    manifest = root / "manifest.toml"
    subprocess.run([str(harness.binary), "manifest", "init", "-f", str(manifest)], check=True, env=harness.env)
    add = [str(harness.binary), "manifest", "add", "-f", str(manifest)]
    subprocess.run(add + ["kernel", "--name", "kernel", "--alias", "linux", "--path", str(root / "kernels" / "kernel")], check=True, env=harness.env)
    subprocess.run(add + ["network", str(root / "network.toml")], check=True, env=harness.env)
    subprocess.run(add + ["vm", str(root / "vms" / "job.toml"), "--output", "firemage/output/result", "--env", "MARKER=apply"], check=True, env=harness.env)
    subprocess.run([str(harness.binary), "manifest", "validate", str(manifest)], check=True, env=harness.env)
    return manifest


def _preserve_logs(harness):
    """Copy every guest and VMM log under the direct data dir into the results dir."""
    if not harness.results.exists() or not harness.direct_dir.exists():
        return
    for source in harness.direct_dir.glob("vms/**/*.log"):
        name = "direct-" + "-".join(source.relative_to(harness.direct_dir / "vms").parts)
        shutil.copyfile(source, harness.results / name)
        (harness.results / name).chmod(0o644)


def _summary_line(result):
    """The foreground run prints one JSON summary line on stderr after the guest exits."""
    lines = [line for line in result.stderr.splitlines() if line.startswith("{")]
    assert lines, result.stderr
    return json.loads(lines[-1])


def _monitored_runs(harness, job):
    """Metadata then pcap runs of the Job: the summary line, rows, the on-disk pcap under the
    direct data dir, and the export, pcap and clear commands against the run."""
    result = _run(harness, ["vm", "start", job, "--monitor", "metadata", "--env", "PROBE=1"], check=False)
    assert result.returncode == 7, result.stderr
    line = _summary_line(result)
    assert line["network_rows"] > 0 and line["denied"] > 0 and line["exit_code"] == 7, line
    totals = json.loads(_run(harness, ["vm", "network", "summary", job]).stdout)
    assert totals["rows"] == line["network_rows"] and totals["pcap_bytes"] == 0, totals
    # The DNS probe leaves under firemage-only only as an nflog drop row.
    drops = json.loads(_run(harness, ["vm", "network", "events", job, "--kind", "drop", "--verdict", "denied"]).stdout)
    assert any(e.get("dst_port") == 53 for e in drops["events"]), drops
    runs = json.loads(_run(harness, ["vm", "run", "list", job]).stdout)["runs"]
    assert (runs[0]["network_rows"], runs[0]["network_bytes"]) == (totals["rows"], 0), runs[0]

    result = _run(harness, ["vm", "start", job, "--monitor", "pcap", "--env", "PROBE=1"], check=False)
    assert result.returncode == 7, result.stderr
    assert _summary_line(result)["network_rows"] > 0
    run = json.loads(_run(harness, ["vm", "run", "list", job]).stdout)["runs"][0]
    pcap = harness.direct_dir / "vms" / job / "runs" / run["id"] / "network.pcap"
    assert pcap.is_file() and pcap.stat().st_size > 24, sorted(p.name for p in pcap.parent.iterdir())
    assert run["network_bytes"] == pcap.stat().st_size, run
    saved = harness.directory / "direct-run.pcap"
    _run(harness, ["vm", "network", "pcap", job, "--run", run["id"], "-o", saved])
    assert saved.read_bytes()[:4] in (b"\xa1\xb2\xc3\xd4", b"\xd4\xc3\xb2\xa1"), saved.read_bytes()[:4]
    exported = harness.directory / "direct-run.jsonl"
    _run(harness, ["vm", "network", "export", job, "--run", run["id"], "-o", exported])
    lines = [json.loads(line) for line in exported.read_text().splitlines() if line]
    assert len(lines) == run["network_rows"] and all(e["run"] == run["id"] for e in lines), lines[:3]
    result = _run(harness, ["vm", "network", "clear", job, "--run", run["id"], "--yes"])
    cleared = json.loads(result.stdout)
    assert cleared["deleted"] == run["network_rows"] and cleared["pcap_removed"], cleared
    assert not any(pcap.parent.glob("network.pcap*")), sorted(p.name for p in pcap.parent.iterdir())
    kept = json.loads(_run(harness, ["vm", "network", "summary", job, "--run", runs[0]["id"]]).stdout)
    assert kept["rows"] == totals["rows"], "clearing one run touched another"
    print("PASS direct mode: monitored metadata and pcap runs, summary line, on-disk pcap, export, pcap, run clear", flush=True)


def direct_mode(harness):
    harness.direct_dir = harness.directory / "direct"
    try:
        _direct_mode(harness)
    finally:
        _preserve_logs(harness)


def _direct_mode(harness):
    _run(harness, [
        "--jailer-uid-base", harness.uid_base, "--jailer-uid-count", harness.uid_count,
        "--jailer-cgroup-parent", harness.cgroup_parent, "--local-asset-roots", harness.directory,
        "init",
    ])
    manifest = _manifest(harness, harness.directory / "manifest")
    for attempt in (1, 2):
        result = _run(harness, ["apply", manifest], check=False)
        assert result.returncode == 7, f"apply #{attempt}: {result.returncode} {result.stderr}"
        assert (harness.direct_dir / "outputs" / "job" / str(attempt) / "firemage/output/result").read_text() == "apply\n"
    vms = json.loads(_run(harness, ["vm", "list"]).stdout)
    job = next(vm["id"] for vm in vms if vm["spec"]["name"] == "job")
    result = _run(harness, ["vm", "start", job, "--env", "MARKER=run3", "--output", "firemage/output/result"], check=False)
    assert result.returncode == 7, result.stderr
    assert (harness.direct_dir / "outputs" / "job" / "3" / "firemage/output/result").read_text() == "run3\n"
    runs = json.loads(_run(harness, ["vm", "run", "list", job]).stdout)["runs"]
    assert [run["number"] for run in runs] == [3, 2, 1]
    second = runs[1]["id"]
    copy = harness.directory / "run2-result"
    _run(harness, ["vm", "file", "cp", job, "firemage/output/result", copy, "--run", second])
    assert copy.read_text() == "apply\n"
    for number in (1, 2, 3):
        assert (harness.direct_dir / "outputs" / "job" / str(number)).is_dir()
    # Ctrl-C on a Persistent VM: clean stop, exit 130, no tap, no nft table, no cgroup.
    persistent_doc = harness.directory / "manifest" / "vms" / "persistent.toml"
    imported = json.loads(_run(harness, ["vm", "import", "--file", persistent_doc]).stdout)
    command = [str(harness.binary), "direct", "-d", str(harness.direct_dir), "vm", "start", imported["id"]]
    process = subprocess.Popen(command, env=harness.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    # The foreground process holds the directory lock, so readiness comes from its serial log.
    serial = harness.direct_dir / "vms" / imported["id"] / "serial.log"
    wait_for("persistent guest ready", lambda: serial.is_file() and "FIREMAGE_DIRECT_READY" in serial.read_text(errors="replace"))
    time.sleep(2)
    process.send_signal(signal.SIGINT)
    stdout, stderr = process.communicate(timeout=120)
    assert process.returncode == 130, f"{process.returncode} {stderr}"
    assert "FIREMAGE_DIRECT_READY" in stdout, "serial output was echoed to stdout"
    taps = subprocess.run(["ip", "-o", "link"], capture_output=True, text=True).stdout
    assert "fm" not in taps or imported["id"][:10] not in taps, taps
    tables = subprocess.run(["nft", "list", "tables"], capture_output=True, text=True).stdout
    assert "netdev fm" not in tables, tables
    cgroup = Path("/sys/fs/cgroup") / harness.cgroup_parent
    assert not any(cgroup.glob("*-*-*")), list(cgroup.iterdir()) if cgroup.exists() else []
    _monitored_runs(harness, job)
    _preserve_logs(harness)
    _run(harness, ["dispose", "--yes"])
    assert not harness.direct_dir.exists()
    assert not any(harness.directory.rglob("network.pcap*")), "dispose left pcap files behind"
    taps = subprocess.run(["ip", "-o", "link"], capture_output=True, text=True).stdout
    assert "fm" not in taps or job[:10] not in taps, taps
    assert "netdev fm" not in subprocess.run(["nft", "list", "tables"], capture_output=True, text=True).stdout
    # The configured parent cgroup is the harness's own; dispose only removes VM children.
    assert not cgroup.exists() or not any(child.is_dir() for child in cgroup.iterdir()), list(cgroup.iterdir())
    cleanup_cgroup(harness.cgroup_parent)
    print("PASS direct mode: manifest apply x2, third run with override, run-scoped read, SIGINT exit 130, monitored runs, dispose", flush=True)
