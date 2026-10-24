#!/usr/bin/env python3
"""Narrow SOCKS infrastructure acceptance on a disposable, confirmed runner host."""
import signal

from progress import case, run
from vm.harness import Harness
from vm.socks import verify


def interrupted(number, _frame):
    raise SystemExit(128 + number)


@case("test-socks.py")
def main():
    signal.signal(signal.SIGTERM, interrupted)
    with Harness() as harness:
        run("VM SOCKS IPv4 TCP and UDP", verify, harness)
        run("VM SOCKS IPv6 TCP and UDP", verify, harness, ipv6=True)


if __name__ == "__main__":
    main()
