#!/usr/bin/env python3
"""Run real Firecracker guests through a released Firemage HTTPS server."""
from progress import case, run
import signal

from vm.cases import host_only, lifecycle, offline, serial_terminal, service_maps
from vm.asset_install import verify as asset_install
from vm.harness import Harness
from vm.egress import isolated_egress
from vm.network_monitor import network_monitoring
from vm.memory_reclaim import verify as memory_reclaim
from vm.security import isolated_processes
from vm.oci import private_oci
from vm.direct_mounts import verify as direct_mounts
from vm.ipv6 import verify as ipv6
from vm.hardware import verify as hardware
from vm.credentials import verify as credentials
from vm.mount_permissions_fixture import ensure_git_runtime
from vm.policy_routing_operator import ensure_setpriv
from raw_usb.cases import verify as raw_usb


def interrupted(number, _frame):
    raise SystemExit(128 + number)


@case("test-vm.py")
def main():
    signal.signal(signal.SIGTERM, interrupted)
    ensure_git_runtime()
    ensure_setpriv()
    with Harness() as harness:
        run("Jailed process isolation", isolated_processes, harness)
        run("Git asset installation and refresh", asset_install, harness)
        run("Managed credentials", credentials, harness)
        run("Service maps", service_maps, harness)
        run("Policy routing and IPv6", ipv6, harness, routing_only=True)
        run("IPv6 network security and recovery", ipv6, harness)
        run("Hardware guests", hardware, harness)
        run("Raw USB guests", raw_usb, harness)
        run("Offline guest", offline, harness)
        run("Private OCI and managed guests", private_oci, harness)
        run("Direct mount guest", direct_mounts, harness)
        run("VM lifecycle and snapshots", lifecycle, harness)
        run("Serial terminal", serial_terminal, harness)
        run("Guest memory reclaim", memory_reclaim, harness)
        run("Host-only network", host_only, harness)
        run("Egress policies", isolated_egress, harness)
        run("Network monitoring", network_monitoring, harness)
    print("Real Firecracker VM acceptance passed", flush=True)


if __name__ == "__main__":
    main()
