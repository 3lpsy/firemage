"""Bounded bundle parsing, prerequisites, and task-owned resource cleanup."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import stat
import subprocess
import tempfile
import threading
import time

SCHEMA = 1
BASELINE = "fcfe0ea2e98a5ceb0c125c0c8eded1f57056ba1d"
SCRIPTS = ("run", "contract", "profiles", "fixtures", "oracle", "metrics", "session",
           "scenarios", "recovery", "objects", "guest", "guest_fixture", "report", "worker_diagnostic", "worker_memory", "tests")
BINARIES = ("firemage-mount-bench", "firemage-mount-bench-baseline", "firemage-mount-bench-faults", "firemage",
            "firemage-guest", "firemage-tests-infra")
MARKER = ".firemage-benchmark"
KERNEL_SHA = "e20e46d0c36c55c0d1014eb20576171b3f3d922260d9f792017aeff53af3d4f2"
GARAGE_SHA = "f98d317942bb341151a2775162016bb50cf86b865d0108de03eb5db16e2120cd"


class Unsupported(RuntimeError):
    pass


class RetainBundle(RuntimeError):
    pass


class StopRequested(BaseException):
    def __init__(self, number):
        self.signal = number
        super().__init__(f"benchmark stopped by signal {number}")


_stop_signal = None
_case_expired = False
_cleanup_depth = 0


def interrupted(number, _frame):
    global _stop_signal, _case_expired
    if _stop_signal is not None:
        return
    if number == signal.SIGALRM:
        _case_expired = True
        if not _cleanup_depth:
            raise TimeoutError("benchmark case alarm expired")
        return
    _stop_signal = number
    signal.alarm(0)
    if not _cleanup_depth:
        raise StopRequested(number)


def stop_signal():
    return _stop_signal


def ensure_running():
    if _stop_signal is not None:
        raise StopRequested(_stop_signal)
    ensure_case_running()


def ensure_case_running():
    if _case_expired and _stop_signal is None:
        raise TimeoutError("benchmark case alarm expired")


def is_case_expired():
    return _case_expired


def reset_case_expiry():
    global _case_expired
    _case_expired = False


@contextlib.contextmanager
def cleanup_phase(*, check_case=True):
    global _cleanup_depth
    main = threading.current_thread() is threading.main_thread()
    if main:
        _cleanup_depth += 1
    completed = False
    try:
        yield
        completed = True
    finally:
        if main:
            _cleanup_depth -= 1
            if not _cleanup_depth and completed and check_case:
                ensure_case_running()


def digest(path):
    with open(path, "rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def json_line(data, maximum=4 * 1024 * 1024):
    if len(data) > maximum or not data.endswith(b"\n"):
        raise ValueError("oversized or incomplete probe JSON line")
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("duplicate probe JSON key")
            result[key] = value
        return result
    def invalid_constant(value):
        raise ValueError(f"invalid JSON numeric constant: {value}")
    value = json.loads(data, object_pairs_hook=unique, parse_constant=invalid_constant)
    if not isinstance(value, dict):
        raise ValueError("probe JSON must be an object")
    return value


def bundle_manifest(bundle):
    bundle = Path(bundle).resolve(strict=True)
    manifest_path = bundle / "benchmark.json"
    if manifest_path.is_symlink() or not manifest_path.is_file() or manifest_path.stat().st_size > 256 * 1024:
        raise ValueError("invalid benchmark manifest")
    manifest = json.loads(manifest_path.read_text())
    if manifest.get("schema") != SCHEMA or manifest.get("baseline") != BASELINE:
        raise ValueError("unsupported benchmark manifest schema or baseline")
    expected = set(BINARIES) | {f"scripts/bench/{name}.py" for name in SCRIPTS}
    if set(manifest.get("files", {})) != expected:
        raise ValueError("benchmark inventory differs from the explicit file allowlist")
    total = 0
    for name, record in manifest["files"].items():
        path = bundle / name
        maximum = 512 * 1024 * 1024 if name in BINARIES else 256 * 1024
        size = record.get("size")
        if type(size) is not int or not 0 <= size <= maximum:
            raise ValueError(f"benchmark artifact exceeds its size bound: {name}")
        total += size
        if total > 2 * 1024 ** 3:
            raise ValueError("benchmark bundle exceeds 2 GiB")
        if any(part.is_symlink() for part in (path, *path.parents) if part != bundle.parent):
            raise ValueError(f"symlink in bundle path: {name}")
        if not path.is_file() or path.stat().st_size != record["size"] or digest(path) != record["sha256"]:
            raise ValueError(f"benchmark artifact checksum mismatch: {name}")
        if name in BINARIES and not os.access(path, os.X_OK):
            raise ValueError(f"benchmark binary is not executable: {name}")
    return manifest


def copy_verified(source, destination, size, sha256):
    descriptor = os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, "rb") as incoming:
        info = os.fstat(incoming.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size != size:
            raise ValueError(f"changed benchmark artifact: {source.name}")
        checksum = hashlib.sha256()
        remaining = size
        with destination.open("xb") as outgoing:
            while remaining:
                block = incoming.read(min(1024 * 1024, remaining))
                if not block:
                    raise ValueError(f"short benchmark artifact: {source.name}")
                outgoing.write(block)
                checksum.update(block)
                remaining -= len(block)
            if incoming.read(1) or checksum.hexdigest() != sha256:
                raise ValueError(f"changed benchmark artifact: {source.name}")


@contextlib.contextmanager
def staged_bundle(source, manifest, parent=Path("/var/tmp")):
    if bundle_manifest(source) != manifest:
        raise ValueError("source benchmark manifest changed after verification")
    root = Path(tempfile.mkdtemp(prefix="fm-bench-bundle-", dir=parent))
    try:
        (root / MARKER).write_text("firemage-mount-bench-v1\n")
    except BaseException:
        (root / MARKER).unlink(missing_ok=True)
        root.rmdir()
        raise
    remove = True
    try:
        root.chmod(0o711)
        bundle = root / "bundle"
        (bundle / "scripts" / "bench").mkdir(parents=True, mode=0o755)
        for directory in (bundle, bundle / "scripts", bundle / "scripts" / "bench"):
            directory.chmod(0o755)
        for name, record in manifest["files"].items():
            destination = bundle / name
            copy_verified(Path(source) / name, destination, record["size"], record["sha256"])
            destination.chmod(0o555 if name in BINARIES else 0o444)
        # Serialize the captured, verified manifest instead of trusting a second source read.
        (bundle / "benchmark.json").write_text(json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n")
        (bundle / "benchmark.json").chmod(0o444)
        if bundle_manifest(bundle) != manifest:
            raise ValueError("staged benchmark manifest changed")
        yield bundle
    except RetainBundle as error:
        remove = False
        raise RetainBundle(f"{error}; retained staged bundle: {root}") from error
    finally:
        if remove:
            with cleanup_phase():
                remove_owned(root, Path(parent))


def executable_preflight(bundle, drop_identity):
    records = {}
    for name in BINARIES:
        ensure_running()
        process = subprocess.Popen([str(bundle / name), "--help"], cwd=bundle,
            env=clean_environment(), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, start_new_session=True, preexec_fn=drop_identity)
        output = bytearray()
        deadline = time.monotonic() + 10
        try:
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError(f"benchmark executable preflight timed out: {name}")
                if not select.select([process.stdout], [], [], remaining)[0]:
                    continue
                block = os.read(process.stdout.fileno(), 65536)
                if not block:
                    break
                if len(output) + len(block) > 65536:
                    raise ValueError(f"benchmark executable help exceeded 64 KiB: {name}")
                output.extend(block)
            code = process.wait(timeout=max(0.001, deadline - time.monotonic()))
            probe = name.startswith("firemage-mount-bench")
            if code != (1 if probe else 0) or (probe and output != b"mount benchmark: usage: firemage-mount-bench --session CONFIG\n"):
                raise RuntimeError(f"benchmark executable preflight failed: {name}, exit {code}: {output[:4096].decode(errors='replace')}")
            records[name] = {"exit_code": code, "output_bytes": len(output)}
        finally:
            stop_group(process)
            process.stdout.close()
    return records


def clean_environment():
    return {"PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "PYTHONDONTWRITEBYTECODE": "1",
            "RUST_BACKTRACE": "1", "RUST_LOG": "warn"}


def owned_root(parent, name):
    root = Path(parent) / name
    root.mkdir(mode=0o700)
    (root / MARKER).write_text("firemage-mount-bench-v1\n")
    return root


def remove_owned(root, parent):
    root, parent = Path(root), Path(parent).resolve(strict=True)
    if root.is_symlink() or root.parent.resolve(strict=True) != parent or root == parent:
        raise ValueError("refusing cleanup outside the immediate owned parent")
    marker = root / MARKER
    if marker.is_symlink() or marker.read_text() != "firemage-mount-bench-v1\n":
        raise ValueError("refusing cleanup without benchmark ownership marker")
    mountpoints = [line.split()[4] for line in Path("/proc/self/mountinfo").read_text().splitlines()]
    if any(point == str(root) or point.startswith(str(root) + "/") for point in mountpoints):
        raise RuntimeError("owned mount remains; preserving scratch")
    shutil.rmtree(root)


@cleanup_phase()
def stop_group(process, timeout=10):
    group = process.pid
    deadline = time.monotonic() + timeout
    try:
        os.killpg(group, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(group, signal.SIGKILL)
        process.wait(timeout=timeout)
    # A wrapper may exit before its children finish handling TERM and writing evidence.
    while group_members(group) and time.monotonic() < deadline:
        time.sleep(min(0.05, max(0, deadline - time.monotonic())))
    # Descendants can outlive their leader. The group belongs to this unreused session.
    try:
        os.killpg(group, signal.SIGKILL)
    except ProcessLookupError:
        pass
    deadline = time.monotonic() + timeout
    while True:
        remaining = group_members(group)
        if not remaining:
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(f"owned process group survived cleanup: {remaining}")
        time.sleep(0.05)


def group_members(group):
    remaining = []
    for path in Path("/proc").iterdir():
        if not path.name.isdigit():
            continue
        try:
            fields = (path / "stat").read_text().rsplit(")", 1)[1].split()
            if int(fields[2]) != group or int(fields[3]) != group:
                continue
            pid = int(path.name)
            if fields[0] == "Z":
                try:
                    os.waitpid(pid, os.WNOHANG)
                except ChildProcessError:
                    pass
            if path.exists():
                remaining.append(pid)
        except (FileNotFoundError, ProcessLookupError):
            pass
    return remaining


def prerequisites(fixtures, scratch, *, guest=False, objects=False):
    if os.geteuid() != 0:
        raise RuntimeError("benchmark child requires root in its private namespace")
    if sorted(name for _, name in socket.if_nameindex()) != ["lo"]:
        raise RuntimeError("benchmark namespace contains a non-loopback network interface")
    required = ("bwrap", "unshare", "ip", "mount", "openssl", "debugfs", "e2fsck", "resize2fs")
    for name in required:
        if not shutil.which(name):
            raise RuntimeError(f"missing required pre-staged tool: {name}")
    free = shutil.disk_usage(scratch).free
    if free < 16 * 1024 ** 3:
        raise RuntimeError("full corpus requires 16 GiB free scratch space; it will not be reduced")
    records = {}
    names = []
    if guest:
        if not os.access("/dev/kvm", os.R_OK | os.W_OK):
            raise RuntimeError("required real-guest benchmark needs accessible nested KVM")
        names.extend(("kernel", "rootfs.ext4", "firecracker", "jailer"))
    if objects:
        names.append("garage")
    if names:
        for name in names:
            path = Path(fixtures) / name if name in ("kernel", "rootfs.ext4", "garage") else Path(shutil.which(name) or "")
            if not path.is_file() or path.is_symlink():
                raise RuntimeError(f"missing regular pre-staged fixture: {name}")
            sha = digest(path)
            pinned = {"kernel": KERNEL_SHA, "garage": GARAGE_SHA}.get(name)
            if pinned and sha != pinned:
                raise RuntimeError(f"pinned fixture checksum mismatch: {name}")
            records[name] = {"path": str(path.resolve()), "sha256": sha, "size": path.stat().st_size}
    return {"fixtures": records, "free_disk_bytes": free, "kernel": os.uname().release,
            "cpu": Path("/proc/cpuinfo").read_text()[:32768],
            "memory": Path("/proc/meminfo").read_text(),
            "mounts": Path("/proc/self/mountinfo").read_text()[:65536],
            "cache_condition": "new case files and empty journals; physical cache uncontrolled",
            "physical_host_pressure": None}
