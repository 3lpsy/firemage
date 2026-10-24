"""Keep a guest UDP session active across credential, network and VM lifecycle changes."""
from pathlib import Path
import select
import socket
import time

from socks_guest import address, blocked, command


def associate(config):
    deadline = time.monotonic() + 145
    while time.monotonic() < deadline:
        try:
            control, reply, relay = command(config["gateway"], config["listener"], 3, "0.0.0.0", 0)
            if reply == 0:
                return control, relay
            control.close()
        except (OSError, AssertionError):
            pass
        time.sleep(1)
    raise AssertionError("UDP association did not recover after the bounded startup hold")


def verify(config):
    packet = b"\0\0\0" + address("lifecycle.acceptance.invalid", config["udp"]) + b"phase"
    response_header = b"\0\0\0" + address("lifecycle.acceptance.invalid", config["udp"])
    deadline = time.monotonic() + 480
    phase, previous, closed_at = None, None, 0
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as datagram:
        datagram.bind(("0.0.0.0", 0))
        datagram.settimeout(1)
        while time.monotonic() < deadline:
            control, relay = associate(config)
            if previous and time.monotonic() - closed_at < 120:
                assert relay != previous, "gateway reused a quarantined UDP tuple"
            with control:
                while time.monotonic() < deadline:
                    if select.select([control], [], [], 0)[0]:
                        assert control.recv(1) == b"", "unexpected UDP control payload"
                        blocked(datagram, packet, relay)
                        previous, closed_at = relay, time.monotonic()
                        print("FIREMAGE_SOCKS_LIFECYCLE_CLOSED", flush=True)
                        break
                    datagram.sendto(packet, relay)
                    try:
                        response, peer = datagram.recvfrom(65535)
                    except TimeoutError:
                        print("FIREMAGE_SOCKS_LIFECYCLE_BLOCKED", flush=True)
                        continue
                    assert peer == relay and response.startswith(response_header), (peer, response)
                    current = response[len(response_header):].decode()
                    if current != phase:
                        print(f"FIREMAGE_SOCKS_LIFECYCLE_{current.upper()}", flush=True)
                        phase = current
                    if current == "finish":
                        Path("/firemage/output/result").write_text("socks-lifecycle-ok\n")
                        return
                    time.sleep(0.2)
    raise AssertionError("SOCKS lifecycle host stages timed out")
