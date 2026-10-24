"""Real non-root CAP_NET_ADMIN coordination in a disposable mount/network namespace."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import time

from .policy_routing_operator import GROUP, UID, Operator


def verify(harness):
    results = harness.results / "routing-capabilities"
    results.mkdir(parents=True, exist_ok=True)
    result = subprocess.run(["unshare", "--mount", "--net", "--propagation", "private",
                             sys.executable, "-m", "vm.policy_routing_capabilities", "--inner",
                             str(harness.binary), str(results)],
                            cwd=Path(__file__).parent.parent, timeout=180)
    assert result.returncode == 0, f"capability-only routing coordination failed: {result.returncode}"
    print("PASS routing coordination: real non-root CAP_NET_ADMIN, read-only Doctor, protected group inode, actual disposal lock and substituted-inode rejection", flush=True)


def kernel(*arguments):
    subprocess.run([str(value) for value in arguments], check=True, capture_output=True,
                   text=True, timeout=30)


def lock_path():
    namespace = Path("/proc/self/ns/net").stat()
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    return Path("/run/firemage-network", f"lock.{boot}.{namespace.st_dev}.{namespace.st_ino}")


def provision(path):
    descriptor = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o660)
    try:
        os.fchown(descriptor, 0, GROUP)
        os.fchmod(descriptor, 0o660)
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def provision_directory(path):
    path.mkdir(mode=0o755)
    path.chmod(0o755)


def root_doctor(operator, evidence, lock):
    result = subprocess.run([operator.binary, "-c", operator.config, "doctor", "--json",
                             "-d", operator.directory], env=operator.env, capture_output=True,
                            text=True, timeout=30)
    assert result.returncode in (0, 1), result.stderr
    row = next(row for row in json.loads(result.stdout)["checks"] if row["id"] == "network-routing-lock")
    assert row["status"] == "ok" and "can provision" in row["message"], row
    assert not lock.parent.exists(), "read-only root Doctor provisioned the lock directory"
    evidence["root_readonly"] = row


def substitution(operator, path, evidence):
    with path.open("r+") as held:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        original = os.fstat(held.fileno())
        data = operator.data()
        process = subprocess.Popen(operator.command(operator.dispose_arguments(data)),
                                   cwd=operator.directory, env=operator.env,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            deadline = time.monotonic() + 8
            pinned = False
            while time.monotonic() < deadline and process.poll() is None:
                for descriptor in Path(f"/proc/{process.pid}/fd").iterdir():
                    try:
                        metadata = descriptor.stat()
                    except FileNotFoundError:
                        continue
                    pinned |= (metadata.st_dev, metadata.st_ino) == (original.st_dev, original.st_ino)
                if pinned:
                    break
                time.sleep(0.02)
            assert pinned, "disposal never opened the inode held by the fixture"
            saved = path.with_suffix(".held")
            path.rename(saved)
            provision(path)
            current = path.stat()
            assert (current.st_dev, current.st_ino) != (original.st_dev, original.st_ino)
            operator.doctor("new_safe_inode_readiness", True)
            status, _, error = operator.finish(process, "inflight_substitution")
            assert status != 0 and "inode was substituted" in error, error
            assert data.exists(), "failed disposal erased its data directory"
            assert saved.exists() and path.exists(), "disposal erased either lock inode"
            evidence["substitution"] = {"pinned_inode": original.st_ino, "replacement_inode": current.st_ino}
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)


def cases(operator, evidence):
    path = lock_path()
    root_doctor(operator, evidence, path)
    operator.doctor("missing_directory", False)
    assert not path.parent.exists(), "non-root Doctor provisioned a directory"
    provision_directory(path.parent)
    directory = path.parent.stat()
    assert directory.st_uid == 0 and stat.S_IMODE(directory.st_mode) == 0o755, directory
    operator.doctor("missing_file", False)
    operator.dispose("missing_disposal", False)
    assert not path.exists(), "non-root command provisioned a lock"
    provision(path)
    original = path.stat()
    assert original.st_uid == 0 and original.st_gid == GROUP and stat.S_IMODE(original.st_mode) == 0o660
    operator.doctor("safe_group_file", True)
    operator.dispose("safe_disposal", True)
    assert path.stat().st_ino == original.st_ino, "successful disposal unlinked the coordination inode"
    operator.doctor("missing_capability", False, capable=False)
    operator.dispose("missing_capability_disposal", False, capable=False)
    operator.doctor("wrong_group", False, group=GROUP + 1)
    operator.dispose("wrong_group_disposal", False, group=GROUP + 1)
    alias = path.with_suffix(".hardlink")
    os.link(path, alias)
    try:
        operator.doctor("hardlinked_file", False)
        operator.dispose("hardlinked_disposal", False)
        assert path.stat().st_nlink == 2 and alias.exists()
    finally:
        alias.unlink()
    path.chmod(0o666)
    operator.doctor("writable_file", False)
    operator.dispose("writable_disposal", False)
    assert stat.S_IMODE(path.stat().st_mode) == 0o666
    path.chmod(0o660)
    saved = path.with_suffix(".saved")
    path.rename(saved)
    path.symlink_to(saved)
    try:
        operator.doctor("symlinked_file", False)
        operator.dispose("symlinked_disposal", False)
        assert path.is_symlink() and saved.stat().st_ino == original.st_ino
    finally:
        path.unlink()
        saved.rename(path)
    path.parent.chmod(0o775)
    operator.doctor("writable_ancestor", False)
    operator.dispose("writable_ancestor_disposal", False)
    path.parent.chmod(0o755)
    substitution(operator, path, evidence)
    operator.doctor("after_substitution", True)
    operator.dispose("after_substitution_disposal", True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--inner", action="store_true", required=True)
    parser.add_argument("binary", type=Path)
    parser.add_argument("results", type=Path)
    arguments = parser.parse_args()
    assert os.geteuid() == 0, "capability fixture requires actual root setup"
    kernel("mount", "-t", "tmpfs", "-o", "mode=755,nosuid,nodev", "tmpfs", "/run")
    evidence = {"setup_uid": os.geteuid(), "namespace": os.readlink("/proc/self/ns/net"),
                "uid_map": Path("/proc/self/uid_map").read_text(), "complete": False}
    try:
        with tempfile.TemporaryDirectory(prefix="fm-routing-operator-") as directory:
            directory = Path(directory)
            directory.chmod(0o755)
            binary = directory / "firemage"
            shutil.copyfile(arguments.binary, binary)
            binary.chmod(0o755)
            cases(Operator(binary, directory, evidence), evidence)
            evidence["complete"] = True
    finally:
        (arguments.results / "capability-lock.json").write_text(json.dumps(evidence, indent=2))


if __name__ == "__main__":
    main()
