"""Fixed read-only kernel layout callbacks for both isolated USB processes."""
import json
import socket
import threading

from .common import line
from .usbfs_host import identity


def intervals(device):
    result = []
    for interface in sorted(device.glob(device.name + ":*")):
        for endpoint in interface.glob("ep_*"):
            address = int((endpoint / "bEndpointAddress").read_text(), 16)
            kind = int((endpoint / "bmAttributes").read_text(), 16) & 3
            result.append([address & 15 if kind == 0 else address,
                           int((endpoint / "bInterval").read_text(), 16)])
    assert len(result) <= 30 and len({item[0] for item in result}) == len(result)
    return sorted(result)


def layout(device):
    result = {"configuration": int((device / "bConfigurationValue").read_text().strip() or "0"),
              "alternates": [], "endpoints": []}
    for interface in sorted(device.glob(device.name + ":*")):
        number = int((interface / "bInterfaceNumber").read_text(), 16)
        alternate = int((interface / "bAlternateSetting").read_text(), 10)
        result["alternates"].append([number, alternate])
        for endpoint in interface.glob("ep_*"):
            address = int((endpoint / "bEndpointAddress").read_text(), 16)
            kind = int((endpoint / "bmAttributes").read_text(), 16) & 3
            result["endpoints"].append({"interface": number, "address": address & 15 if kind == 0 else address,
                "transfer_type": ["control", "isochronous", "bulk", "interrupt"][kind]})
    result["alternates"].sort()
    result["endpoints"].sort(key=lambda item: (item["address"], item["interface"]))
    return result


class Observer:
    def __init__(self, claim):
        self.claim = claim
        self.parent, self.child = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
        self.stopping = threading.Event()
        self.confirmations = 0
        self.errors = []
        self.initial = {"devid": claim.gadget.devid, "descriptors": list((claim.device / "descriptors").read_bytes()),
                        "observed": layout(claim.device)}
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self):
        try:
            while not self.stopping.is_set():
                request = json.loads(line(self.parent))
                assert identity(self.claim.device) == self.claim.key, "fixed observer device connection changed"
                if request == {"op": "initial"}:
                    result = self.initial
                else:
                    assert request in ({"op": "observe"}, {"op": "usbfs_layout"}), "unknown fixed observer operation"
                    result = layout(self.claim.device)
                    if request["op"] == "usbfs_layout":
                        result = {"observed": result, "intervals": intervals(self.claim.device),
                                  "speed": {"1.5": 1, "12": 2, "480": 3, "5000": 5, "10000": 6, "20000": 6}[
                                      (self.claim.device / "speed").read_text().strip()]}
                        assert layout(self.claim.device) == result["observed"], "cached endpoint layout changed"
                    assert identity(self.claim.device) == self.claim.key
                    self.confirmations += 1
                self.parent.sendall(json.dumps(result).encode() + b"\n")
        except (EOFError, BrokenPipeError, ConnectionResetError):
            pass
        except Exception as error:
            if not self.stopping.is_set():
                self.errors.append(str(error))
        finally:
            self.parent.close()

    def close(self):
        self.stopping.set()
        self.child.close()
        try:
            self.parent.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.thread.join(timeout=3)
        assert not self.thread.is_alive(), "USBFS observer did not stop"
