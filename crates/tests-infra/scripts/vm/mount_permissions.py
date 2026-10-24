"""Real non-root checkout ownership and trusted guest bind-topology acceptance."""
import contextlib
import json
import os
from pathlib import Path
import platform
import secrets
import subprocess

from .cli_shell import Shell
from .accounts import OWNERS, account_diagnostics, account_userdata
from .harness import wait_for, workload_ready
from .mount_permissions_fixture import prepare

USER = "mount-owner"
UID = 1000
READY = "MOUNT_PERMISSIONS_READY"
GIT = ("env GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null HOME=/tmp "
       "/opt/mount-git/loader --inhibit-cache --library-path /opt/mount-git/lib /opt/mount-git/git")
PYTHON = ("env PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1 "
          "PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload "
          "/opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
          "/opt/service-python/python3")


def shell(harness, vm, script, user="root"):
    code, output = Shell(harness, [vm, "--user", user, "--", "sh", "-c", script]).wait()
    if code != 0:
        # Preserve the failed user's result and capture only public runtime inode metadata.
        machine = platform.machine()
        metadata = ("for p in / /bin /bin/sh /bin/busybox /lib /tmp /var/tmp /etc /etc/passwd /etc/group "
                    f"/lib/ld-musl-{machine}.so.1 /opt /opt/service-python /opt/service-python/loader "
                    "/opt/service-python/python3 /opt/service-python/lib /opt/mount-git "
                    "/opt/mount-git/loader /opt/mount-git/git /opt/mount-git/lib; "
                    "do stat -c '%n %F %u:%g %a' \"$p\"; done; readlink /bin/sh;\n" +
                    account_diagnostics(OWNERS))
        probe = None
        try:
            probe = Shell(harness, [vm, "--user", "root", "--", "sh", "-c", metadata])
            diagnostic = probe.wait(timeout=10)
        except Exception as error:
            diagnostic = ("metadata probe failed", str(error)[:2000])
            if probe is not None:
                with contextlib.suppress(Exception):
                    probe.process.kill()
                    probe.wait(timeout=5)
        raise AssertionError((code, output, "public runtime metadata", str(diagnostic)[:8192]))
    return output


def attachment(mount_id, path, uid=UID, mode=0o750, gid=UID):
    permissions = {"directory_mode": mode}
    if uid is not None:
        permissions["uid"] = uid
    if gid is not None:
        permissions["gid"] = gid
    return {"mount_id": mount_id, "guest_path": path, "permissions": permissions, "startup": "blocking"}


def verify(harness, _rootfs):
    source = harness.mount_root / "permissions"
    source.mkdir(mode=0o755)
    git_environment = dict(os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null")
    subprocess.run(["git", "init", "--quiet", "--template=", str(source)],
                   env=git_environment, check=True, capture_output=True, timeout=10)
    (source / "tracked").write_text("ownership fixture\n")
    subprocess.run(["git", "-C", str(source), "add", "tracked"],
                   env=git_environment, check=True, capture_output=True, timeout=10)
    for path in [source, *source.rglob("*")]:
        os.chown(path, harness.uid_base, harness.uid_base)
    original = source.stat()
    mount = harness.request("POST", "/v1/mounts", {
        "name": "guest-root-permissions", "source": {"kind": "local", "path": str(source)},
        "ignore": [], "conflict_policy": "host-wins"})
    mount_id = mount["id"]
    disk = prepare(harness)
    account_setup = account_userdata(OWNERS)
    userdata = account_setup + "test \"$(stat -c '%u:%g:%a' /permissions/existing)\" = 1000:1000:750\n"
    script = f"set -eu\nprintf '{READY}\\n'\nwhile :; do sleep 1; done\n"
    vm = None
    try:
        vm = harness.define("mount-permissions", script, kind="persistent", memory_mib=256,
            rootfs={"kind": "local", "path": str(disk)}, mount_init="managed-v1", web_terminal={},
            userdata=userdata, mounts=[attachment(mount_id, "/permissions/existing")],
            volumes=[{"name": "cache", "size_mib": 64, "guest_path": "/cache"}],
            files=[{"path": "run.sh", "content": script}, {"path": "mount-aliases.py",
                "content": Path(__file__).with_name("mount_permissions_guest.py").read_text()}])
        for _ in range(2):
            ready = workload_ready(harness, vm, READY)
            harness.action(vm, "start")
            wait_for("non-root mount ownership workload", ready)
            checkout(harness, vm, "/permissions/existing", source)
            shell(harness, vm, "test \"$(stat -c '%u:%g:%a' /permissions)\" = 0:0:755")
            harness.action(vm, "stop")
            harness.state(vm, "stopped")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
        spec["userdata"] = account_setup
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        ready = workload_ready(harness, vm, READY)
        harness.action(vm, "start")
        wait_for("plain boot before first live attach", ready)
        shell(harness, vm, "mkdir -p /permissions/live; chmod 700 /permissions/live")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [attachment(mount_id, "/permissions/live")]})
        checkout(harness, vm, "/permissions/live", source)
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [attachment(mount_id, "/permissions/live", uid=1001, gid=None, mode=0o770)]})
        shell(harness, vm, "test \"$(stat -c '%u:%g:%a' /permissions/live)\" = 1001:1000:770")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [attachment(mount_id, "/permissions/live", uid=None, gid=1001, mode=0o770)]})
        shell(harness, vm, "test \"$(stat -c '%u:%g:%a' /permissions/live)\" = 1001:1001:770")
        rename_into_root(harness, vm, "/permissions/live", source, "mount-owner-two")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        output = shell(harness, vm, f"{PYTHON} /firemage/input/mount-aliases.py")
        assert "FIREMAGE_MOUNT_ALIASES_REJECTED" in output, output
        sentinel = "/cache/.mount-permissions-sentinel"
        shell(harness, vm, f"set -eu; printf '%s' {secrets.token_hex(16)} > {sentinel}; "
              f"chown 0:0 {sentinel}; chmod 400 {sentinel}")
        volume_probe = f"stat -c '%n %u:%g:%a:%i:%d' /cache {sentinel}; cat {sentinel}"
        volume_before = shell(harness, vm, volume_probe)
        before = harness.request("GET", f"/v1/vms/{vm}")
        bindings = harness.request("GET", f"/v1/mounts/{mount_id}")["attachments"]
        run = harness.request("GET", f"/v1/vms/{vm}/mounts/status")
        assert before["spec"].get("mounts", []) == [] and bindings == [], (before, bindings)
        assert run["availability"] == "current" and run["run_token"], run
        try:
            harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [attachment(mount_id, "/cache")]})
        except AssertionError as error:
            prefix = f"PUT /v1/vms/{vm}/mounts: HTTP 400: "
            assert str(error).startswith(prefix), error
            assert json.loads(str(error)[len(prefix):]) == {
                "error": "volume cache cannot be at or under a synchronized mount"}, error
        else:
            raise AssertionError("synchronized attachment replaced a volume root")
        after = harness.request("GET", f"/v1/vms/{vm}")
        assert after["state"] == "running" and after["spec_revision"] == before["spec_revision"], after
        assert after["spec"].get("mounts", []) == before["spec"].get("mounts", []), after
        assert harness.request("GET", f"/v1/mounts/{mount_id}")["attachments"] == bindings
        current = harness.request("GET", f"/v1/vms/{vm}/mounts/status")
        assert current["availability"] == "current" and current["run_token"] == run["run_token"], current
        assert shell(harness, vm, volume_probe) == volume_before, "volume root rejection changed private storage"
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [attachment(mount_id, "/cache/project")]})
        checkout(harness, vm, "/cache/project", source)
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        assert shell(harness, vm, volume_probe) == volume_before, "volume child changed its parent or sentinel"
        final = source.stat()
        assert (final.st_uid, final.st_gid, final.st_mode) == (original.st_uid, original.st_gid, original.st_mode)
        print("PASS guest mount permissions: non-root Git, direct-child rename, restart, live attach and replacement, "
              "protected bind aliases, volume root rejection and child, unchanged ancestors and host source", flush=True)
    finally:
        if vm:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount_id}")
    return disk


def checkout(harness, vm, path, source):
    shell(harness, vm, f"/usr/local/bin/firemage-guest mounts wait {path} --timeout 120", USER)
    shell(harness, vm, f"set -eu; test \"$(stat -c '%u:%g:%a' {path})\" = 1000:1000:750; "
        f"test \"$(stat -c '%u:%g' {path}/tracked)\" = 1000:1000", USER)
    rename_into_root(harness, vm, path, source, USER)


def rename_into_root(harness, vm, path, source, user):
    shell(harness, vm, f"/usr/local/bin/firemage-guest mounts wait {path} --timeout 120", user)
    token = secrets.token_hex(16)
    shell(harness, vm, f"set -eu; cd {path}; {GIT} status --porcelain; "
        f"printf '%s' {token} > /tmp/mount-permissions-write; "
        "mv -f /tmp/mount-permissions-write ./guest-renamed", user)
    wait_for("current non-root rename reaches source", lambda: (source / "guest-renamed").read_text() == token
             if (source / "guest-renamed").is_file() else False)
