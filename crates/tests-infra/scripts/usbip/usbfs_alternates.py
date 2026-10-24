"""Restore a real host class driver's nonzero alternate after partial takeover."""
from types import SimpleNamespace

from .devices import Device
from .usbfs_host import Claim
from .usbfs_fd import interfaces


def verify(report):
    with Device("ecm") as device:
        saved = Claim(SimpleNamespace(device=device.device, serial=device.serial, devid=device.devid,
                                      stop_echo=lambda: None))
        assert any(row["alternate"] == 1 and row["driver"] for row in saved.interfaces), saved.interfaces
        primary = None
        try:
            saved.takeover()
            assert not interfaces(device.device), "unconfigured takeover retained host interfaces"
            assert saved.restore()
            assert interfaces(device.device) == saved.interfaces
            report["nondefault_alternate_restored"] = {"original": saved.interfaces,
                                                        "restored": interfaces(device.device)}
            print("PASS USBFS alternate recovery: FD-scoped ECM takeover restores original drivers and alternate1", flush=True)
        except BaseException as error:
            primary = error
            raise
        finally:
            try:
                saved.restore()
            except Exception as error:
                if primary is None:
                    raise
                primary.add_note(f"ECM restoration cleanup: {error}")
