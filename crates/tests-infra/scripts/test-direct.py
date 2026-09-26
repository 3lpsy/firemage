#!/usr/bin/env python3
"""Run the daemonless `firemage direct` acceptance case with real Firecracker guests."""
import signal

from vm.direct import direct_mode
from vm.harness import Harness


def interrupted(number, _frame):
    raise SystemExit(128 + number)


def main():
    signal.signal(signal.SIGTERM, interrupted)
    with Harness() as harness:
        direct_mode(harness)
    print("Direct mode acceptance passed", flush=True)


if __name__ == "__main__":
    main()
