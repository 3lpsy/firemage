#!/usr/bin/env python3
"""Run the daemonless `firemage direct` acceptance case with real Firecracker guests."""
from progress import case, run
import signal

from vm.direct import direct_mode
from vm.harness import Harness
from vm.ipv6 import verify as ipv6
from vm.hardware_direct import verify as hardware
from raw_usb.direct import verify as raw_usb


def interrupted(number, _frame):
    raise SystemExit(128 + number)


@case("test-direct.py")
def main():
    signal.signal(signal.SIGTERM, interrupted)
    with Harness() as harness:
        run("Direct lifecycle and services", direct_mode, harness)
        run("Direct IPv6", ipv6, harness, direct=True)
        run("Direct hardware", hardware, harness)
        run("Direct raw USB", raw_usb, harness)
    print("Direct mode acceptance passed", flush=True)


if __name__ == "__main__":
    main()
