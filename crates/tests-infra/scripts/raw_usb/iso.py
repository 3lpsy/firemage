"""Candidate host adapter and managed guest exercise actual USBFS ISO in both kernels."""
import contextlib
import errno
import hashlib
import json
import os
from pathlib import Path
import time

from usbip.iso_peer import CONFIG, DEVICE
from usbip.usbfs_fd import interfaces
from usbip.usbfs_host import identity
from usbip.usbfs_iso_host import IsoHost
from vm.harness import wait_for
from vm.database import read_snapshot


def verify(fixture, guest):
    from .cases import journal
    before = {item["id"] for item in fixture.inventory()["observations"]}
    descriptor_hash = hashlib.sha256(DEVICE + CONFIG).hexdigest()
    primary = None
    worker_groups = []
    worker_parent = Path("/sys/fs/cgroup") / (fixture.harness.cgroup_parent + "-usb")
    before_groups = set(worker_parent.glob("usb-*"))
    with IsoHost(import_only=True) as host:
        original_interfaces = wait_for("host ISO interface", lambda: rows if len(rows := interfaces(host.device)) == 1 else None)
        assert original_interfaces[0]["alternate"] == 0 and original_interfaces[0]["driver"] is None
        original_configuration = (host.device / "bConfigurationValue").read_text().strip()

        def observation():
            matches = [item for item in fixture.inventory()["observations"] if item["id"] not in before
                       and item["identity"]["kind"] == "raw-usb"
                       and item["identity"]["descriptor_sha256"] == descriptor_hash]
            assert len(matches) <= 1, "synthetic ISO host observation is ambiguous"
            return matches[0] if matches else None

        observed = wait_for("new exact synthetic ISO observation", observation)
        assert observed["lifetime"] == "temporary" and identity(host.device) == host.key
        matching = []
        for path in Path("/sys/bus/usb/devices").iterdir():
            with contextlib.suppress(FileNotFoundError):
                if (path / "descriptors").read_bytes() == DEVICE + CONFIG:
                    matching.append(identity(path))
        assert matching == [host.key], "ISO catalog selection requires one exact host connection"
        device = fixture.enroll_observation(observed, "raw-iso")
        try:
            host.quiesced = False
            guest.grants([device])
            wait_for("managed guest ISO enumeration", lambda: guest.call({"op": "iso-status"})["present"], 30)
            wait_for("image grants ISO usbfs access", lambda: guest.call({"op": "iso-access", "uid": 2000},
                     allow_error=True).get("opened"), 15)
            assert guest.call({"op": "iso-access", "uid": 2001}) == {"denied": True, "uid": 2001}
            leases = journal(fixture.harness, guest.vm)
            assert len(leases) == 1 and leases[0][2] == "attached", leases
            records = read_snapshot(fixture.harness.data / "firemage.db",
                "SELECT record FROM hardware_usb_leases WHERE id=? AND vm_id=?",
                (leases[0][0], guest.vm), deadline=time.monotonic() + 5)
            record = json.loads(records[0][0])
            assert record["transport"] == "usbfs-v1", record
            assert record["device"]["key"] == {"boot": Path("/proc/sys/kernel/random/boot_id").read_text().strip(),
                "bus_id": host.device.name, "bus": int(host.key[3]), "device": int(host.key[4]),
                "inode": host.key[2], "filesystem": host.key[1], "descriptor_sha256": descriptor_hash, "serial": None}
            worker_groups = [worker_parent / ("usb-" + lease) for lease, _, _ in leases]
            assert all("populated 1" in (group / "cgroup.events").read_text().splitlines() for group in worker_groups)
            transfer = guest.call({"op": "iso-exchange"})
            assert transfer == {"in_bytes": 112, "out_bytes": 256, "packet_errors": 1,
                                "cancelled": True, "real_usbfs_vhci": True, "uid": 2000}, transfer
            assert host.peer.counts["iso_in"] == 3 and host.peer.counts["iso_out"] == 1
            assert host.peer.counts["unlinks"] == 1 and not host.peer.pending
            fixture.report["isochronous"] = {"managed_guest": True, "candidate_host_adapter": True,
                "production_validator": True, "real_host_usbfs": True, "no_network": True,
                "transfer": transfer, "physical_timing": "not tested"}
        except BaseException as error:
            primary = error
            raise
        finally:
            try:
                guest.grants([])
                assert not journal(fixture.harness, guest.vm), "ISO revoke retained its lease"
                worker_groups.extend(set(worker_parent.glob("usb-*")) - before_groups)
                assert all(not group.exists() for group in worker_groups), "ISO revoke retained workers"
                host.quiesced = True
                wait_for("managed ISO guest detached", lambda: not guest.call({"op": "iso-status"})["present"])
                assert identity(host.device) == host.key
                assert (host.device / "bConfigurationValue").read_text().strip() == original_configuration
                assert interfaces(host.device) == original_interfaces
            except Exception as error:
                if not host.quiesced:
                    try:
                        force_quiescence(fixture, worker_parent, before_groups, worker_groups)
                        host.quiesced = True
                    except Exception as fallback:
                        error.add_note(f"ISO worker shutdown failed: {fallback}")
                if primary is None:
                    raise
                primary.add_note(f"managed ISO cleanup failed: {error}")
                for note in getattr(error, "__notes__", []):
                    primary.add_note(note)
    fixture.report["iso_cleanup_errors"] = host.cleanup_errors
    print("PASS managed ISO: candidate adapter/validator, real host and guest USBFS, non-root IN/OUT, packet errors and unlink", flush=True)


def force_quiescence(fixture, parent, before, known):
    # Stop the test-owned daemon before fencing every new lease; it must not spawn replacements.
    fixture.harness.stop_server()
    with contextlib.ExitStack() as stack:
        pinned = []
        for path in set(known) | (set(parent.glob("usb-*")) - before):
            assert path.parent == parent and path.name.startswith("usb-")
            try:
                descriptor = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
            except FileNotFoundError:
                continue
            stack.callback(os.close, descriptor)
            pinned.append(descriptor)
        errors = []
        for descriptor in pinned:
            try:
                control = os.open("cgroup.kill", os.O_WRONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=descriptor)
                with os.fdopen(control, "w") as output:
                    output.write("1")
            except OSError as error:
                if error.errno not in (errno.ENOENT, errno.ENODEV):
                    errors.append(str(error))
        assert not errors, errors

        def empty():
            for descriptor in pinned:
                try:
                    control = os.open("cgroup.events", os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=descriptor)
                except OSError as error:
                    if error.errno in (errno.ENOENT, errno.ENODEV):
                        continue
                    raise
                with os.fdopen(control) as source:
                    if "populated 0" not in source.read(4096).splitlines():
                        return False
            return True

        wait_for("managed ISO workers terminated before host import cleanup", empty, 15)
