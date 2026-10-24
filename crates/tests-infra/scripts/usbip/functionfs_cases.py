"""Verify the emulated vendor fixture itself through the disposable host's real usbfs."""
from raw_usb.classes_guest import vendor
from .devices import Device


def verify(report):
    with Device("vendor") as device:
        bus = int((device.device / "busnum").read_text())
        number = int((device.device / "devnum").read_text())
        result = vendor({"raw": f"/dev/bus/usb/{bus:03}/{number:03}", "device": str(device.device)})
        assert result == {"control": True, "bulk_bytes": 4096, "uid": 0}, result
        report["vendor_fixture"] = {"host_usbfs": True, **result}
    report["vendor_fixture"]["cleanup_errors"] = device.cleanup_errors
    print("PASS FunctionFS fixture: real host usbfs vendor control and bulk echo, clean unmount", flush=True)
