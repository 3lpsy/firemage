#!/usr/bin/env python3
"""Focused required raw USB acceptance on an explicitly authorized disposable host."""
from progress import case, run
import signal

from raw_usb.cases import verify as managed
from raw_usb.direct import verify as direct
from vm.harness import Harness


@case("test-raw-usb.py")
def main():
    signal.signal(signal.SIGTERM, lambda number, _frame: exit(128 + number))
    with Harness() as harness:
        run("Managed raw USB", managed, harness)
        run("Direct raw USB", direct, harness)
    print("Raw USB acceptance passed", flush=True)


if __name__ == "__main__":
    main()
