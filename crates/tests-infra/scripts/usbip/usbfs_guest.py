"""Exercise repeated wire configuration changes with guest class drivers quiesced."""
import ctypes
import os
from pathlib import Path


class Control(ctypes.Structure):
    _fields_ = [("type", ctypes.c_uint8), ("request", ctypes.c_uint8), ("value", ctypes.c_uint16),
                ("index", ctypes.c_uint16), ("length", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                ("data", ctypes.c_void_p)]


def mutate(reset=False):
    matches = [item for item in Path("/sys/bus/usb/devices").iterdir()
               if (item / "serial").is_file() and (item / "serial").read_text().startswith("fm-proof-")]
    assert len(matches) == 1, matches
    device = matches[0]
    configuration = int((device / "bConfigurationValue").read_text())
    interfaces = []
    for interface in sorted(device.glob(device.name + ":*")):
        driver = (interface / "driver").resolve(strict=True) if (interface / "driver").exists() else None
        interfaces.append((interface, driver, int((interface / "bInterfaceNumber").read_text(), 16),
                           int((interface / "bAlternateSetting").read_text())))
    for interface, driver, _, _ in interfaces:
        if driver and (interface / "driver").exists():
            (driver / "unbind").write_text(interface.name)
    bus = int((device / "busnum").read_text())
    number = int((device / "devnum").read_text())
    descriptor = os.open(f"/dev/bus/usb/{bus:03}/{number:03}", os.O_RDWR)
    try:
        libc = ctypes.CDLL(None, use_errno=True)
        requests = [Control(0x23, 3, 4, 1, 0, 5000, None)] if reset else [
            Control(0, 9, configuration, 0, 0, 5000, None),
            *[Control(1, 11, alternate, number, 0, 5000, None) for _, _, number, alternate in interfaces]]
        for request in requests:
            result = libc.ioctl(descriptor, 0xc0185500, ctypes.byref(request))
            if result < 0:
                raise OSError(ctypes.get_errno(), "USBFS proof guest control failed")
            assert result == 0
    finally:
        os.close(descriptor)
        for interface, driver, _, _ in interfaces:
            if driver and interface.exists() and not (interface / "driver").exists():
                (driver / "bind").write_text(interface.name)
    return {"configuration": configuration, "alternates": len(interfaces)}
