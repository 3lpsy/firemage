"""Real VHCI/usbfs ISO traffic through the production parser and confined worker."""
import contextlib
import hashlib
import json
from pathlib import Path
import select
import socket
import subprocess
import tempfile
from types import SimpleNamespace

from . import control
from .common import request, wait_for
from .iso_peer import DEVID, Peer


def verify_guest(kernel, helper, relay, results, report):
    from .boot import Guest
    arguments = SimpleNamespace(kernel=Path(kernel).resolve(strict=True),
                                guest_helper=Path(helper).resolve(strict=True), relay=Path(relay).resolve(strict=True))
    results = Path(results) / "raw-usb-iso"
    results.mkdir()
    report["iso_inputs"] = {name + "_sha256": hashlib.sha256(path.read_bytes()).hexdigest()
                            for name, path in vars(arguments).items()}
    with tempfile.TemporaryDirectory(prefix="fm-usbip-iso-", dir="/var/lib") as temporary:
        with Guest(Path(temporary), arguments.kernel, arguments.guest_helper, results) as guest:
            verify(arguments, results, guest, report)


def verify(arguments, results, guest, report):
    assert not request(guest.vsock, {"op": "iso-status"})["present"]
    hello = control.prepare(guest.vsock, DEVID, 3)
    process = None
    peer = None
    failure = None
    try:
        with contextlib.ExitStack() as stack:
            log = stack.enter_context((results / "usbip-iso-worker.log").open("wb"))
            kernel, relay = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
            observe, observed = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
            for connection in (kernel, relay, observe, observed):
                stack.enter_context(connection)
            peer = stack.enter_context(Peer(kernel, observe))
            data = stack.enter_context(control.handoff(guest.vsock, hello))
            process = subprocess.Popen([str(arguments.relay), "--synthetic", str(relay.fileno()), str(data.fileno()),
                                        str(observed.fileno()), "65534", "65534"],
                                       pass_fds=(relay.fileno(), data.fileno(), observed.fileno()),
                                       stdout=subprocess.PIPE, stderr=log)
            relay.close()
            data.close()
            observed.close()
            readable, _, _ = select.select([process.stdout], [], [], 15)
            assert readable, "synthetic ISO worker was not ready"
            ready = json.loads(process.stdout.readline(4096))
            assert ready["ready"] and ready["production_validator"], ready
            wait_for("real VHCI synthetic device", lambda: request(guest.vsock, {"op": "iso-status"})["present"], 20)
            control.attached(guest.vsock, hello)
            transfer = request(guest.vsock, {"op": "iso-exchange"})
            assert transfer == {"in_bytes": 112, "out_bytes": 256, "packet_errors": 1,
                                "cancelled": True, "real_usbfs_vhci": True}, transfer
            assert peer.counts["iso_in"] == 3 and peer.counts["iso_out"] == 1 and peer.counts["unlinks"] == 1
            assert peer.counts["layout_observations"] >= 2, peer.counts
            control.detach(guest.vsock, hello)
            process.wait(timeout=10)
            assert process.returncode == 0, "synthetic ISO worker failed"
            wait_for("synthetic VHCI disconnect", lambda: not request(guest.vsock, {"op": "iso-status"})["present"])
            report["isochronous"] = {"synthetic_real_vhci": True, "physical_streaming": "not tested",
                                     "transfer": transfer, "peer": dict(peer.counts)}
            print("PASS ISO transport: real guest VHCI/usbfs, compact IN, OUT bytes, packet errors and pending unlink", flush=True)
    except BaseException as error:
        failure = error
        raise
    finally:
        cleanup_errors = []
        try:
            if process and process.poll() is None:
                process.kill()
                process.wait(timeout=10)
            if process and process.stdout:
                process.stdout.close()
        except Exception as error:
            cleanup_errors.append(str(error))
        try:
            control.detach(guest.vsock, hello)
        except Exception as error:
            cleanup_errors.append(str(error))
        if peer:
            report["iso_peer_errors"] = list(peer.errors)
        report["iso_cleanup_errors"] = cleanup_errors
        if cleanup_errors:
            message = f"ISO fixture cleanup failed: {cleanup_errors}"
            if failure is not None:
                failure.add_note(message)
            else:
                raise AssertionError(message)
