#!/usr/bin/env python3
"""Exercise remote directory workers through the real CLI and TLS server without KVM."""
from progress import case
import importlib.util
import json
import os
from pathlib import Path
import signal
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.request

spec = importlib.util.spec_from_file_location("cli_acceptance", Path(__file__).with_name("test-cli.py"))
cli = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cli)


def wait_for(label, operation, seconds=45):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = operation()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError("timed out: " + label)


def stop(process):
    if process.poll() is None:
        process.send_signal(signal.SIGCONT)
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def worker_pid(server):
    children = set()
    for task in Path(f"/proc/{server.pid}/task").iterdir():
        try:
            children.update(map(int, (task / "children").read_text().split()))
        except FileNotFoundError:
            pass
    workers = []
    for pid in children:
        try:
            if b"--internal-mount-worker" in Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0"):
                workers.append(pid)
        except FileNotFoundError:
            pass
    assert len(workers) == 1, "expected exactly one test-owned mount worker"
    return workers[0]


def ensure_worker_identity(supervisor, uid, gid, directory):
    pending = [worker_pid(supervisor)]
    checked = 0
    while pending:
        pid = pending.pop()
        process = Path(f"/proc/{pid}")
        status = dict(line.split(":", 1) for line in (process / "status").read_text().splitlines())
        assert list(map(int, status["Uid"].split())) == [uid] * 4, "worker retained unexpected host UID"
        assert list(map(int, status["Gid"].split())) == [gid] * 4, "worker retained unexpected host GID"
        if os.geteuid() == 0:
            assert not status["Groups"].strip(), "worker retained supplementary host groups"
        checked += 1
        for task in (process / "task").iterdir():
            pending.extend(map(int, (task / "children").read_text().split()))
    assert checked >= 2, "worker confinement supervisor has no worker child"
    ancestor = directory.stat()
    assert ancestor.st_uid == os.geteuid() and ancestor.st_mode & 0o777 == 0o700, \
        "mount confinement changed the private source ancestor"


@case("test-mount-remote.py")
def main():
    binary = cli.BINARY
    assert binary.is_file() and os.access(binary, os.X_OK), binary
    assert shutil.which("bwrap"), "bubblewrap is required"
    with tempfile.TemporaryDirectory(prefix="fm-remote-", dir="/tmp") as temporary:
        directory = Path(temporary)
        uid, gid = (65534, 65534) if os.geteuid() == 0 else (os.geteuid(), os.getegid())
        env = {k: v for k, v in os.environ.items() if not k.startswith("FIREMAGE_")}
        env["XDG_CONFIG_HOME"] = str(directory / "config")
        env["FIREMAGE_MOUNT_POLICY"] = f"allow_remote = true\nworker_uid = {uid}\nworker_gid = {gid}\n"
        cert, key = directory / "cert.pem", directory / "key.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
            "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "extendedKeyUsage=serverAuth",
            "-keyout", key, "-out", cert], check=True, capture_output=True)
        cli.prompted(["user", "bootstrap", "operator", "--data-dir", str(directory / "server")], env, 2)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        base = f"https://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
            urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=cert)))
        processes = []
        logs = []
        with (directory / "server.log").open("wb") as server_log:
            server = subprocess.Popen([binary, "serve", "--listen", f"127.0.0.1:{port}",
                "--data-dir", directory / "server", "--tls-cert", cert, "--tls-key", key],
                env=env, stdout=server_log, stderr=server_log)
            try:
                def healthy():
                    assert server.poll() is None, (directory / "server.log").read_text()
                    try:
                        with opener.open(base + "/health", timeout=1) as response:
                            return json.load(response)["status"] == "ok"
                    except OSError:
                        return False
                wait_for("TLS server", healthy)
                cli.prompted(["login", "--url", base, "--ca-cert", str(cert), "--username", "operator"], env, 1)

                def command(*args):
                    result = subprocess.run([binary, *args], env=env, capture_output=True, text=True, timeout=30)
                    assert result.returncode == 0, f"{args}: {result.stderr}"
                    return json.loads(result.stdout) if result.stdout.strip() else None

                mount_file = directory / "mount.toml"
                mount_file.write_text('name = "remote-acceptance"\n[source]\nkind = "remote"\nendpoint_id = "worktree"\n')
                mount_id = command("mount", "create", "--file", str(mount_file))["id"]
                token = command("apitoken", "create", "mount-source", "--expires-at", str(int(time.time()) + 3600))["token"]
                token_id = next(row["id"] for row in command("apitoken", "list") if row["name"] == "mount-source")
                roots = []

                def connect(number):
                    root = directory / f"source-{number}"
                    root.mkdir()
                    if os.geteuid() == 0:
                        os.chown(root, uid, gid)
                    (root / "keep").write_text(f"source-{number}\n")
                    os.chown(root / "keep", uid, gid)
                    (root / "keep").chmod(0o600)
                    roots.append(root)
                    log = (directory / f"client-{number}.log").open("wb")
                    logs.append(log)
                    process = subprocess.Popen([binary, "mount", "connect", mount_id, root,
                        "--state", directory / f"client-state-{number}", "--uid", str(uid), "--gid", str(gid)],
                        env=env | {"FIREMAGE_APITOKEN": token}, stdout=log, stderr=log)
                    processes.append(process)
                    return process

                first = connect(1)
                status = wait_for("connected source", lambda: (value if value and value["source_connected"] else None)
                    if (value := command("mount", "status", mount_id)) else None)
                epoch = status["source_epoch"]
                assert status["attachments"] == 0
                ensure_worker_identity(server, uid, gid, directory)
                ensure_worker_identity(first, uid, gid, directory)
                first.send_signal(signal.SIGSTOP)
                second = connect(2)
                replacement = wait_for("source epoch replacement", lambda: (value if value and value["source_connected"] and value["source_epoch"] > epoch else None)
                    if (value := command("mount", "status", mount_id)) else None)
                assert second.poll() is None
                stop(first)
                assert command("mount", "status", mount_id)["source_epoch"] == replacement["source_epoch"]
                os.kill(worker_pid(server), signal.SIGKILL)
                third = connect(3)
                def recovered():
                    assert third.poll() is None, "replacement client exited"
                    try:
                        value = command("mount", "status", mount_id)
                    except AssertionError:
                        return None
                    return value and value["source_connected"] and value["source_epoch"] > replacement["source_epoch"]
                wait_for("worker crash recovery", recovered)
                assert third.poll() is None
                ensure_worker_identity(server, uid, gid, directory)
                command("apitoken", "delete", token_id)
                wait_for("source token revocation", lambda: (value is None or not value["source_connected"])
                    if (value := command("mount", "status", mount_id)) else True)
                stop(second)
                stop(third)
                command("mount", "delete", mount_id)
                for number, root in enumerate(roots, 1):
                    assert (root / "keep").read_text() == f"source-{number}\n"
                print("PASS remote mounts: TLS worker handshake, source replacement, stale disconnect fencing, worker crash recovery, token revocation, source preservation")
            finally:
                for process in processes:
                    stop(process)
                stop(server)
                for log in logs:
                    log.close()
                results = os.environ.get("FIREMAGE_CI_RESULTS_DIR")
                if results:
                    for log in directory.glob("*.log"):
                        shutil.copyfile(log, Path(results) / ("remote-" + log.name))
                elif server.returncode not in (0, -signal.SIGINT):
                    print((directory / "server.log").read_text())


if __name__ == "__main__":
    main()
