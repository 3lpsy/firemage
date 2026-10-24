#!/usr/bin/env python3
"""Confirmed USBFS lifecycle proof on test-owned emulated devices and a real guest."""
from progress import case
import argparse
import faulthandler
import hashlib
import json
import os
from pathlib import Path
import signal
import tempfile

from usbip.boot import Guest
from usbip.common import request
from usbip.gadget import Gadget
from usbip.usbfs_cases import attachment, replacement
from usbip.usbfs_alternates import verify as alternates
from usbip.functionfs_cases import verify as vendor_fixture
from usbip.usbfs_iso import verify as iso


def interrupted(number, _frame):
    raise SystemExit(128 + number)


@case("test-usbfs.py")
def main():
    faulthandler.enable()
    faulthandler.dump_traceback_later(90, repeat=True)
    parser = argparse.ArgumentParser()
    for name in ("kernel", "guest-helper", "relay", "adapter"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--confirm", action="store_true")
    arguments = parser.parse_args()
    assert arguments.confirm and os.geteuid() == 0, "USBFS proof requires explicit root --confirm"
    assert not Path("/sys/module/usbip_host").exists(), "USBFS proof must run without usbip_host loaded"
    for name in ("kernel", "guest_helper", "relay", "adapter"):
        path = getattr(arguments, name).resolve(strict=True)
        assert path.is_file(), path
        setattr(arguments, name, path)
    signal.signal(signal.SIGTERM, interrupted)
    results = Path(os.environ.get("FIREMAGE_CI_RESULTS_DIR", "target/usbfs-proof")).resolve()
    results.mkdir(parents=True, exist_ok=True)
    report = {"backend": "usbfs", "scope": "FD-scoped CDC lifecycle and nested USBFS/VHCI isochronous transfers",
              "remaining_gates": ["physical UVC/audio compatibility"], "physical_device_compatibility": "not established by emulation",
              "inputs": {name: hashlib.sha256(getattr(arguments, name).read_bytes()).hexdigest()
                         for name in ("kernel", "guest_helper", "relay", "adapter")}}
    gadget = Gadget(configurations=2)
    try:
        with tempfile.TemporaryDirectory(prefix="fm-usbfs-", dir="/var/lib") as temporary:
            with Guest(Path(temporary), arguments.kernel, arguments.guest_helper, results) as guest, gadget:
                print("USBFS_STAGE original configuration2", flush=True)
                gadget.stop_echo()
                (gadget.device / "bConfigurationValue").write_text("2")
                assert (gadget.device / "bConfigurationValue").read_text().strip() == "2"
                report["original_configuration"] = 2
                report["baseline_host_bytes"] = gadget.host_exchange()
                assert not request(guest.vsock, {"op": "status"})["nodes"]
                for mode in ("partial", "detach", "adapter", "worker", "daemon", "mutation"):
                    print("USBFS_STAGE lifecycle " + mode, flush=True)
                    attachment(arguments, results, guest, gadget, mode, report)
                print("USBFS_STAGE same-port replacement", flush=True)
                replacement(arguments, results, guest, gadget, report)
                print("USBFS_STAGE original alternate1", flush=True)
                alternates(report)
                vendor_fixture(report)
                print("USBFS_STAGE nested host USBFS and guest VHCI ISO", flush=True)
                iso(arguments, results, guest, report)
                report.update(production_guest_helper=True, production_frame_validator=True,
                              confined_usbfs=True, host_usbip_module=False, network_required=False,
                              fd_scoped_takeover=True, nondefault_configuration_restored=True)
        report["passed"] = True
    except BaseException as error:
        report["passed"] = False
        report["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        report["cleanup_errors"] = gadget.cleanup_errors
        report["cases"] = {}
        for path in results.glob("usbfs-*.json"):
            try:
                report["cases"][path.stem] = json.loads(path.read_text())
            except Exception as error:
                report["cases"][path.stem] = {"report_error": str(error)}
        (results / "usbip-proof.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
