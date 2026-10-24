"""Shared directory synchronization and frozen-workload snapshot acceptance."""
import contextlib
import os
from pathlib import Path

from .harness import wait_for
from .security import socket_process
from . import mount_filter_exceptions


def verify(harness, rootfs):
    from .mount_permissions import verify as verify_permissions
    permissions_disk = verify_permissions(harness, rootfs)
    from .mount_read_only import verify as verify_read_only
    verify_read_only(harness, permissions_disk)
    from .mount_races import verify as verify_races
    verify_races(harness, rootfs)
    source = harness.mount_root / "shared"
    source.mkdir(mode=0o755)
    os.chown(source, harness.uid_base, harness.uid_base)
    (source / "source").write_text("before\n")
    os.chown(source / "source", harness.uid_base, harness.uid_base)
    (source / "source").chmod(0o600)
    mount_filter_exceptions.seed(source, harness.uid_base)
    outside = harness.mount_root / "outside"
    outside.write_text("unchanged\n")
    (source / "host-absolute").symlink_to(source / "source")
    (source / "host-outside").symlink_to(outside)
    for link in ("host-absolute", "host-outside"):
        os.lchown(source / link, harness.uid_base, harness.uid_base)
    mount = harness.request("POST", "/v1/mounts", {
        "name": "shared-acceptance", "source": {"kind": "local", "path": str(source)},
        "conflict_policy": "host-wins",
        "ignore": mount_filter_exceptions.RULES,
        "limits": {"max_entries": 1000, "max_file_bytes": 1048576,
                   "max_total_bytes": 8388608},
    })
    mount_id = mount["id"]
    vms = []
    snapshot = None
    oversized = source / "oversized"
    try:
        with oversized.open("wb") as file:
            file.truncate(1048576 + 1)
        os.chown(oversized, harness.uid_base, harness.uid_base)
        oversized.chmod(0o600)
        for name in ("alpha", "beta"):
            script = f"""set -eu
{mount_filter_exceptions.INITIAL_CHECK}
[ ! -e /workspace/oversized ]
[ "$(cat /workspace/source)" = before ]
[ "$(readlink /workspace/host-absolute)" = source ]
[ "$(cat /workspace/host-absolute)" = before ]
[ ! -e /workspace/host-outside ] && [ ! -L /workspace/host-outside ]
printf 'guest-{name}\\n' > /workspace/{name}.created
ln -sf /workspace/{name}.created /workspace/{name}.absolute
printf 'MOUNT_READY_{name}\\n'
while :; do
    printf 'MOUNT_OBSERVED_{name}:%s\\n' "$(cat /workspace/source)"
    if [ -f /workspace/{name}.request ] && ! cmp -s /workspace/{name}.request /workspace/{name}.reply; then
        [ ! -e /workspace/oversized ]
        cp /workspace/{name}.request /workspace/{name}.reply
    fi
    sleep 1
done
"""
            vm = harness.define("mount-" + name, script, rootfs=rootfs, kind="persistent",
                boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
                userdata='test "$(cat /workspace/source)" = before\n',
                mounts=[{"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}])
            vms.append(vm)
            assert harness.action(vm, "start", timeout=450)["state"] == "running"
            wait_for(name + " initial mount barrier", lambda: f"MOUNT_READY_{name}" in harness.console(vm))
            wait_for(name + " guest write", lambda: (source / f"{name}.created").exists())
            assert (source / f"{name}.created").read_text() == f"guest-{name}\n"
            guest_link = source / f"{name}.absolute"
            wait_for(name + " absolute guest link translated to host", lambda: guest_link.is_symlink())
            assert os.readlink(guest_link) == f"{name}.created"
            assert guest_link.read_text() == f"guest-{name}\n"
            assert os.readlink(source / "host-absolute") == str(source / "source")

            def oversized_issue(vm=vm):
                diagnostic = harness.request("GET", f"/v1/vms/{vm}/mounts/{mount_id}/diagnostics")
                current = diagnostic["current"]
                return current["error"] is None and any(
                    issue["side"] == "source" and issue["path"] == "oversized"
                    and issue["code"] == "file-too-large" for issue in current["issues"])

            wait_for(name + " reports the skipped oversized file", oversized_issue)
        status = harness.request("GET", f"/v1/mounts/{mount_id}/status")
        assert status["attachments"] == 2 and status["source_connected"], status
        for name in ("alpha", "beta"):
            request = harness.mount_root / f"{name}.request"
            request.write_text("roundtrip-" + name)
            os.chown(request, harness.uid_base, harness.uid_base)
            request.chmod(0o600)
            request.replace(source / request.name)
            wait_for(name + " bidirectional roundtrip", lambda: (source / f"{name}.reply").exists())
            assert (source / f"{name}.reply").read_text() == "roundtrip-" + name
        assert oversized.stat().st_size == 1048576 + 1, "skipped source file changed"
        oversized.unlink()
        first, second = vms
        harness.action(first, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{first}/snapshots", {"alias": "mounted-checkpoint"})
        harness.action(first, "stop")
        (source / "source").write_text("after\n")
        wait_for("second VM sees new shared revision", lambda: "MOUNT_OBSERVED_beta:after" in harness.console(second))
        restored = harness.request("POST", f"/v1/vms/{first}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        assert restored["state"] == "paused", restored
        harness.action(first, "resume")
        wait_for("restored workload observes current source", lambda: "MOUNT_OBSERVED_alpha:after" in harness.console(first))
        assert (source / "source").read_text() == "after\n", "snapshot rewound the shared mount"
        harness.request("PUT", f"/v1/vms/{first}/mounts", {"mounts": []})
        request = source / "beta.request"
        request.write_text("after-peer-detach")
        wait_for("shared worker survives peer detach", lambda: (source / "beta.reply").read_text() == "after-peer-detach")
        status = harness.request("GET", f"/v1/mounts/{mount_id}/status")
        assert status["attachments"] == 1, status
        for vm in vms:
            harness.action(vm, "stop")
        wait_for("idle mount worker cleanup", lambda: harness.request("GET", f"/v1/mounts/{mount_id}/status") is None)
        verify_live(harness, rootfs, mount_id, source, vms)
        prepared = harness.define("mount-prepared", "printf 'WORKLOAD_MUST_NOT_RUN\\n'\n", rootfs=rootfs,
            kind="persistent", boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
            mounts=[{"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}])
        vms.append(prepared)
        assert harness.action(prepared, "prepare")["state"] == "ready"
        harness.action(prepared, "stop")
        wait_for("prepared-only worker cleanup", lambda: harness.request("GET", f"/v1/mounts/{mount_id}/status") is None)
        assert harness.action(prepared, "prepare")["state"] == "ready"
        pids = []
        jail = harness.data / "jailer/firecracker" / prepared / "root"
        for socket in (harness.data / "sockets").glob("*.sock"):
            with contextlib.suppress(OSError):
                candidate = socket_process(socket)
                if Path(f"/proc/{candidate}/root").samefile(jail):
                    pids.append(candidate)
        assert len(pids) == 1, "prepared VM process identity missing"
        pid = pids[0]
        # Individually valid sparse files exceed the aggregate limit and must fail startup.
        staged = harness.mount_root / "aggregate-limit"
        staged.mkdir(mode=0o700)
        os.chown(staged, harness.uid_base, harness.uid_base)
        for index in range(9):
            entry = staged / str(index)
            with entry.open("wb") as file:
                file.truncate(1048576)
            os.chown(entry, harness.uid_base, harness.uid_base)
            entry.chmod(0o600)
        aggregate = source / staged.name
        staged.replace(aggregate)
        try:
            try:
                harness.action(prepared, "start", timeout=450)
            except AssertionError as error:
                detail = str(error)
                assert "HTTP 400:" in detail, error
                assert "Mount shared-acceptance:" in detail, error
                assert "mount observed work exceeds limits" in detail, error
            else:
                raise AssertionError("prepared mount started despite failed initial reconciliation")
            failed = harness.request("GET", f"/v1/vms/{prepared}")
            assert failed["state"] == "failed", failed
            assert not Path(f"/proc/{pid}").exists(), "failed prepared VM process survived"
            assert not (Path("/sys/fs/cgroup") / harness.cgroup_parent / prepared).exists(), "failed VM cgroup survived"
            assert "WORKLOAD_MUST_NOT_RUN" not in harness.console(prepared)
            wait_for("failed initial sync worker cleanup", lambda: harness.request("GET", f"/v1/mounts/{mount_id}/status") is None)
        finally:
            for entry in aggregate.iterdir():
                entry.unlink()
            aggregate.rmdir()
        # Stopped beta and the failed prepared VM still attach the mount; the next start uses the update.
        late = source / "late-ignored"
        late.write_text("host-only\n")
        os.chown(late, harness.uid_base, harness.uid_base)
        late.chmod(0o600)
        current = harness.request("GET", f"/v1/mounts/{mount_id}")
        update = {key: value for key, value in current.items()
                  if key not in ("id", "owner_id", "attachments", "grants", "can_write")}
        update["ignore"] = update["ignore"] + ["late-ignored"]
        updated = harness.request("PUT", f"/v1/mounts/{mount_id}", update)
        assert updated["revision"] == current["revision"] + 1, updated
        unsupported = source / "unsupported-fifo"
        os.mkfifo(unsupported)
        try:
            byo = harness.define("mount-byo",
                "if [ -e /workspace/late-ignored ]; then echo leaked; else echo absent; fi"
                " > /firemage/output/ignored\n"
                "cat /workspace/source > /firemage/output/observed\n",
                mount_init="managed-v1", mounts=[{"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}],
                userdata='test "$(cat /workspace/source)" = after\n')
            vms.append(byo)
            harness.action(byo, "start", timeout=450)
            harness.state(byo, "stopped")
            assert harness.output(byo, "observed") == b"after\n"
            marker = harness.output(byo, "ignored")
            assert marker == b"absent\n", f"a path the update ignores reached the guest: {marker!r}"
        finally:
            unsupported.unlink()
        assert late.read_text() == "host-only\n", "newly ignored host file changed"
        assert outside.read_text() == "unchanged\n"
        print("PASS mounts: two VMs, startup barrier, bidirectional changes, confined absolute symlinks in both directions, skipped oversized-file diagnostics, frozen snapshot restore, aggregate-limit prepared start failure, worker cleanup, a skipped FIFO and an update while attached VMs are stopped", flush=True)
    finally:
        oversized.unlink(missing_ok=True)
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        for vm in vms:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount_id}")
    assert (source / "source").exists(), "deleting a mount removed source files"


def verify_live(harness, rootfs, mount_id, source, vms):
    """An agent-enabled VM can acquire and replace its first mount after boot."""
    from .cli_shell import Shell
    vm = harness.define("mount-live", "printf 'LIVE_EMPTY_BOOT\\n'\nwhile :; do sleep 1; done\n",
        rootfs=rootfs, kind="persistent", guest_agent=True,
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw")
    vms.append(vm)
    harness.action(vm, "start", timeout=450)
    wait_for("live mount ordinary workload", lambda: "LIVE_EMPTY_BOOT" in harness.console(vm))
    harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [
        {"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}]})
    spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
    spec["web_terminal"] = {}
    harness.request("PUT", f"/v1/vms/{vm}", spec)
    code, output = Shell(harness, [vm, "--", "cat", "/workspace/source"]).wait()
    assert code == 0 and "after" in output, (code, output)
    mount_filter_exceptions.verify_live(harness, vm, mount_id, source)
    harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [
        {"mount_id": mount_id, "guest_path": "/replacement"}]})
    code, output = Shell(harness, [vm, "--", "sh", "-c",
        "test -f /workspace/source && cat /replacement/source"]).wait()
    assert code == 0 and "after" in output, (code, output)
    harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
    code, output = Shell(harness, [vm, "--", "sh", "-c",
        "test -f /workspace/source && test -f /replacement/source && echo COPIES_RETAINED"]).wait()
    assert code == 0 and "COPIES_RETAINED" in output, (code, output)
    assert (source / "source").read_text() == "after\n"
    spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
    spec.pop("web_terminal", None)
    harness.request("PUT", f"/v1/vms/{vm}", spec)
    harness.action(vm, "pause")
    snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "live-empty-devices"})
    try:
        harness.action(vm, "stop")
        harness.request("POST", f"/v1/vms/{vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        harness.action(vm, "resume")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [
            {"mount_id": mount_id, "guest_path": "/after-restore"}]})
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
    finally:
        harness.action(vm, "stop")
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
    print("PASS live mounts: first attachment after agent-enabled boot, replacement, retained copies, "
          "last detach and empty-feature snapshot restore", flush=True)
