"""Install authenticated Git assets on root and volume disks across two boots."""
import contextlib
import os
from pathlib import Path
import secrets
import shlex
import shutil
import socket
import subprocess
import tempfile

from .harness import wait_for
from .mount_permissions_fixture import prepare
from .service_maps_fixture import free_port

GIT = ("env GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null "
       "/opt/mount-git/loader --inhibit-cache --library-path /opt/mount-git/lib /opt/mount-git/git")


class Source:
    def __init__(self, harness):
        self.harness = harness
        self.user = "fmasset" + secrets.token_hex(4)
        self.port = free_port()
        self.sshd = self.log = None
        self.account_created = False
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null")
        self.directory = Path(tempfile.mkdtemp(prefix="fm-asset-", dir="/tmp"))
        self.repository = self.directory / "repository"
        self.private = self.directory / "private"

    def command(self, *args, **kwargs):
        return subprocess.run(list(map(str, args)), env=self.env, check=True,
                              capture_output=True, timeout=30, **kwargs)

    def git(self, *args):
        return self.command("git", "-C", self.repository, *args).stdout.decode().strip()

    def select(self, revision):
        self.git("reset", "--hard", self.commits[revision])
        # Only this read-only repository is public to the disposable SSH account.
        for path in [self.repository, *self.repository.rglob("*")]:
            if not path.is_symlink():
                path.chmod(0o755 if path.is_dir() or path.stat().st_mode & 0o111 else 0o644)

    def __enter__(self):
        try:
            self.directory.chmod(0o755)
            self.private.mkdir(mode=0o700)
            self.command("git", "init", "--quiet", "--template=", "--initial-branch=main", self.repository)
            self.git("config", "user.name", "Asset acceptance")
            self.git("config", "user.email", "asset@example.invalid")
            self.git("config", "commit.gpgsign", "false")
            (self.repository / ".hidden").write_text("dotfile\n")
            (self.repository / "executable").write_text("#!/bin/sh\nprintf 'executable-ok\\n'\n")
            (self.repository / "executable").chmod(0o755)
            (self.repository / "link").symlink_to("version")
            self.commits = {}
            for revision in ("A", "B", "C"):
                (self.repository / "version").write_text(revision + "\n")
                self.git("add", ".")
                self.git("commit", "--quiet", "-m", revision)
                self.commits[revision] = self.git("rev-parse", "HEAD")
            self.select("A")
            self._ssh()
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def _ssh(self):
        sshd = Path(shutil.which("sshd") or "/usr/sbin/sshd").resolve()
        assert sshd.is_file(), "asset acceptance requires openssh-server"
        assert shutil.which("pkill"), "asset acceptance requires pkill for fixture cleanup"
        for name in ("host", "login"):
            self.command("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.private / name)
        password = self.command("openssl", "passwd", "-6", "-stdin",
                                input=secrets.token_hex(32).encode()).stdout.decode().strip()
        self.command("useradd", "--system", "--no-create-home", "--home-dir", self.directory,
                     "--shell", "/bin/sh", "--password", password, self.user)
        self.account_created = True
        Path("/run/sshd").mkdir(mode=0o755, exist_ok=True)
        upload = shlex.join(["/usr/bin/env", "-i", "PATH=/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM=1",
                            "GIT_CONFIG_GLOBAL=/dev/null", shutil.which("git"), "-c",
                            f"safe.directory={self.repository}", "upload-pack", str(self.repository)])
        config = self.private / "sshd_config"
        config.write_text(
            f"ListenAddress 127.0.0.1\nPort {self.port}\nHostKey {self.private / 'host'}\n"
            f"PidFile {self.private / 'sshd.pid'}\nAuthorizedKeysFile none\n"
            f"AuthorizedKeysCommand /bin/cat {self.private / 'login.pub'}\nAuthorizedKeysCommandUser root\n"
            "StrictModes yes\nPermitRootLogin no\nAuthenticationMethods publickey\n"
            "PasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\n"
            "DisableForwarding yes\nPermitTTY no\nLogLevel VERBOSE\n"
            f"AllowUsers {self.user}\nForceCommand {upload}\n")
        self.command(sshd, "-t", "-f", config)
        self.log = (self.harness.results / "vm-asset-install-sshd.log").open("wb")
        self.sshd = subprocess.Popen([str(sshd), "-D", "-e", "-f", str(config)],
                                     stdout=self.log, stderr=self.log, env=self.env)

        def ready():
            assert self.sshd.poll() is None, "asset fixture sshd exited; inspect vm-asset-install-sshd.log"
            with contextlib.suppress(OSError):
                with socket.create_connection(("127.0.0.1", self.port), timeout=1):
                    return True
        wait_for("asset fixture SSH server", ready, 10)

    def import_asset(self):
        self.harness.request("PUT", "/v1/secrets/asset-install-ssh", {"value": (self.private / "login").read_text()})
        host_key = " ".join((self.private / "host.pub").read_text().split()[:2])
        asset = self.harness.request("POST", "/v1/assets/git", {
            "alias": "guest-install", "url": f"ssh://{self.user}@127.0.0.1:{self.port}{self.repository}",
            "connection": {"route": {"mode": "direct"}},
            "auth": {"ssh": {"username": self.user, "private_key_secret": "asset-install-ssh",
                             "host_key": {"mode": "known_hosts", "known_hosts": f"[127.0.0.1]:{self.port} {host_key}"}}},
            "git": {"reference": {"kind": "branch", "name": "main"}, "submodules": False},
        }, timeout=90)
        assert asset["source_kind"] == "git" and asset["resolved_commit"] == self.commits["A"], asset
        return asset["id"]

    def __exit__(self, *_):
        try:
            if self.sshd:
                self.sshd.terminate()
                try:
                    self.sshd.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    self.sshd.kill()
                    self.sshd.wait(timeout=5)
        finally:
            if self.log:
                self.log.close()
            if self.account_created:
                result = subprocess.run(["pkill", "-KILL", "-u", self.user], capture_output=True, timeout=10)
                assert result.returncode in (0, 1), result.stderr.decode(errors="replace")
                self.command("userdel", self.user)
            shutil.rmtree(self.directory)
            assert not self.directory.exists(), "asset fixture directory survived cleanup"


def userdata(commits):
    return f"""set -eux
git() {{ {GIT} "$@"; }}
[ "$(stat -c %d /opt/asset-install/overlay)" != "$(stat -c %d /opt/asset-install)" ]
expected=A
commit={commits['A']}
if [ -f /asset-install-phase ]; then
    expected=C
    commit={commits['C']}
fi
for mode in replace overlay once; do
    path=/opt/asset-install/$mode
    [ -d "$path/.git" ]
    [ "$(cat "$path/.hidden")" = dotfile ]
    [ "$("$path/executable")" = executable-ok ]
    [ "$(readlink "$path/link")" = version ]
    [ "$(stat -c '%u:%g:%a' "$path/version")" = 0:0:644 ]
    [ "$(git -C "$path" symbolic-ref --short HEAD)" = main ]
    [ "$(git -C "$path" rev-parse --abbrev-ref '@{{upstream}}')" = origin/main ]
    [ ! -e "$path/.git/hooks" ]
    [ ! -e "$path/.git/objects/info/alternates" ]
    if git -C "$path" config --local --get-regexp 'credential|extraheader|proxy|sshcommand|hookspath|include|worktree'; then
        exit 1
    fi
    if grep -rl 'BEGIN OPENSSH PRIVATE KEY' "$path/.git"; then exit 1; fi
    if [ "$mode" = once ]; then
        [ "$(git -C "$path" rev-parse HEAD)" = {commits['A']} ]
        if [ -f /asset-install-phase ]; then
            [ "$(cat "$path/version")" = guest-owned ]
            [ "$(cat "$path/.git/guest-only")" = guest-metadata ]
            [ "$(git -C "$path" diff --name-only)" = version ]
        else
            [ "$(cat "$path/version")" = A ]
        fi
    else
        [ "$(cat "$path/link")" = "$expected" ]
        [ "$(git -C "$path" rev-parse HEAD)" = "$commit" ]
        [ -z "$(git -C "$path" status --porcelain --untracked-files=no)" ]
        [ ! -e "$path/.git/guest-only" ]
    fi
done
if [ -f /asset-install-phase ]; then
    [ ! -e /opt/asset-install/replace/guest-only ]
    [ "$(cat /opt/asset-install/overlay/guest-only)" = guest-extra ]
fi
printf '%s\\n' "$expected" > /firemage/output/asset-userdata
"""


WORKLOAD = """set -eux
if [ -f /asset-install-phase ]; then
    [ "$(cat /firemage/output/asset-userdata)" = C ]
    printf 'second-boot-ok\\n' > /firemage/output/asset-result
else
    [ "$(cat /firemage/output/asset-userdata)" = A ]
    for mode in replace overlay once; do
        printf 'guest-extra\\n' > /opt/asset-install/$mode/guest-only
        printf 'guest-metadata\\n' > /opt/asset-install/$mode/.git/guest-only
    done
    printf 'guest-owned\\n' > /opt/asset-install/once/version
    printf 'first-boot\\n' > /asset-install-phase
    printf 'first-boot-ok\\n' > /firemage/output/asset-result
fi
"""


def verify(harness):
    with Source(harness) as source:
        asset = source.import_asset()
        attachments = [{
            "asset_id": asset, "destination": f"/opt/asset-install/{mode}",
            "directory_mode": "overlay" if mode == "overlay" else "replace",
            "install": "once" if mode == "once" else "every_start",
            "refresh": "cached" if mode == "once" else "on_start",
        } for mode in ("replace", "overlay", "once")]
        vm = harness.define("asset-install", WORKLOAD, kind="persistent", memory_mib=256,
                            rootfs={"kind": "local", "path": str(prepare(harness))},
                            volumes=[{"name": "checkout", "size_mib": 64,
                                      "guest_path": "/opt/asset-install/overlay"}],
                            userdata=userdata(source.commits), attachments=attachments)
        for boot in ("first", "second"):
            if boot == "second":
                source.select("B")
                assert harness.action(vm, "prepare")["state"] == "ready"
                assets = harness.request("GET", "/v1/assets/page")["items"]
                assert next(row for row in assets if row["id"] == asset)["resolved_commit"] == source.commits["B"]
                source.select("C")
            assert harness.action(vm, "start")["state"] == "running"
            harness.state(vm, "stopped")
            assert harness.output(vm, "exit-code") == b"0\n", f"{boot} boot failed; inspect guest serial log"
            assert harness.output(vm, "asset-result") == f"{boot}-boot-ok\n".encode()
            print(f"PASS asset {boot} boot: guest installer completed before userdata and workload", flush=True)
    print("PASS Git assets: strict SSH, ready-start refresh, replace/volume-root overlay, persistent install-once, portable Git metadata", flush=True)
