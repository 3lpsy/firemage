"""Prove guest readiness waits for UDP binding and receivers use the admitted socket."""
import contextlib
import importlib.util
import io
from pathlib import Path
import socket
import sys
import threading
import unittest
from unittest.mock import MagicMock, mock_open, patch

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts" / "vm"
sys.path.insert(0, str(SCRIPTS))
REAL_SOCKET, REAL_THREAD = socket.socket, threading.Thread
GUARD = 10


def load(name):
    specification = importlib.util.spec_from_file_location("fixture_" + name, SCRIPTS / (name + ".py"))
    module = importlib.util.module_from_spec(specification)
    with patch.object(sys, "argv", [name, "127.0.0.1", "9", "127.0.0.2"]), \
            patch.object(Path, "read_text", return_value='{"address":"127.0.0.1","address6":"::1"}'):
        specification.loader.exec_module(module)
    return module


class Datagram:
    def __init__(self, family, bind):
        self.socket = REAL_SOCKET(family, socket.SOCK_DGRAM)
        self.family, self.bind_hook = family, bind
        self.bound, self.closed = False, False

    def bind(self, _address):
        self.bind_hook(self)
        self.socket.bind(("::1" if self.family == socket.AF_INET6 else "127.0.0.1", 0))
        self.bound = True

    def __getattr__(self, name):
        return getattr(self.socket, name)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.socket.close()
        self.closed = True


class Endpoint:
    def __init__(self, *_):
        self.socket = MagicMock()
        self.closed = False

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.server_close()

    def serve_forever(self):
        pass

    def shutdown(self):
        pass

    def server_close(self):
        self.closed = True


class Stop:
    def __init__(self, ready):
        self.signal, self.ready = threading.Event(), ready

    def is_set(self):
        return self.signal.is_set()

    def set(self):
        self.signal.set()

    def wait(self, _timeout):
        self.ready()


class Fixture:
    def __init__(self, name, bind=lambda _socket: None, exchange=False):
        self.module, self.bind_hook, self.exchange = load(name), bind, exchange
        self.datagrams, self.started, self.failures = [], [], []
        self.start_bindings = []
        self.expected = 2 if name == "ipv6_guest" else 1
        self.receivers = []
        self.output = io.StringIO()

    def socket(self, family, kind):
        assert kind == socket.SOCK_DGRAM
        datagram = Datagram(family, self.bind_hook)
        self.datagrams.append(datagram)
        return datagram

    def ready(self):
        assert "_READY " in self.output.getvalue()
        assert len(self.datagrams) == self.expected, "READY preceded UDP socket construction"
        assert all(datagram.bound for datagram in self.datagrams), "READY preceded UDP binding"
        if self.exchange:
            for server in self.datagrams:
                with REAL_SOCKET(server.family, socket.SOCK_DGRAM) as client:
                    client.settimeout(GUARD)
                    client.connect(server.getsockname())
                    for payload in (b"first-datagram\x00\xff", b""):
                        client.send(payload)
                        assert client.recv(65535) == payload

    def thread(self, target, args=(), daemon=False):
        fixture = self

        class Receiver:
            actual = None

            def start(self):
                fixture.started.append((target, args))
                fixture.start_bindings.append(tuple(datagram.bound for datagram in fixture.datagrams))
                if target is fixture.module.udp:
                    def receive():
                        try:
                            target(*args)
                        except BaseException as error:
                            fixture.failures.append(error)
                    self.actual = REAL_THREAD(target=receive, daemon=daemon)
                    fixture.receivers.append(self.actual)
                    self.actual.start()

            def join(self, timeout):
                if self.actual:
                    self.actual.join(timeout)
                    assert not self.actual.is_alive(), "UDP receiver did not settle"

        return Receiver()

    @contextlib.contextmanager
    def installed(self):
        self.module.STOP = Stop(self.ready)
        with contextlib.ExitStack() as patches:
            patches.enter_context(contextlib.redirect_stdout(self.output))
            patches.enter_context(patch.object(self.module.socket, "socket", self.socket))
            patches.enter_context(patch.object(self.module.threading, "Thread", self.thread))
            patches.enter_context(patch.object(self.module.ssl, "SSLContext", return_value=MagicMock()))
            patches.enter_context(patch.object(self.module.http.server, "ThreadingHTTPServer", Endpoint))
            patches.enter_context(patch.object(self.module.socketserver, "ThreadingTCPServer", Endpoint))
            if hasattr(self.module, "EchoServer"):
                patches.enter_context(patch.object(self.module, "EchoServer", Endpoint))
                patches.enter_context(patch.object(self.module, "open", mock_open(), create=True))
            try:
                yield self
            finally:
                self.module.STOP.set()
                for receiver in self.receivers:
                    receiver.join(GUARD)
                    assert not receiver.is_alive(), "UDP test receiver leaked"

    def run(self):
        try:
            self.module.main()
        except BaseException as error:
            self.failures.append(error)


class Readiness(unittest.TestCase):
    def test_delayed_bind_blocks_ready_and_all_endpoint_threads(self):
        for name in ("service_maps_guest", "ipv6_guest"):
            entered, release = threading.Event(), threading.Event()

            def bind(server):
                # Delay IPv6's last family to prove no earlier HTTP endpoint is published.
                if name == "service_maps_guest" or server.family == socket.AF_INET6:
                    entered.set()
                    assert release.wait(GUARD), "delayed binding was not released"

            with self.subTest(name=name), Fixture(name, bind).installed() as fixture:
                task = REAL_THREAD(target=fixture.run)
                task.start()
                try:
                    self.assertTrue(entered.wait(GUARD), fixture.failures)
                    self.assertEqual(fixture.output.getvalue(), "")
                    self.assertEqual(fixture.started, [])
                finally:
                    release.set()
                    task.join(GUARD)
                self.assertFalse(task.is_alive())
                self.assertEqual(fixture.failures, [])
                self.assertIn("_READY ", fixture.output.getvalue())
                self.assertTrue(all(server.closed for server in fixture.datagrams))

    def test_failed_bind_never_publishes_ready_or_starts_endpoint_threads(self):
        for name in ("service_maps_guest", "ipv6_guest"):
            def bind(server):
                if name == "service_maps_guest" or server.family == socket.AF_INET6:
                    raise OSError("fixture bind rejected")

            with self.subTest(name=name), Fixture(name, bind).installed() as fixture:
                try:
                    fixture.module.main()
                except OSError as error:
                    self.assertIn("fixture bind rejected", str(error))
                except BaseException as error:
                    self.fail(f"Startup must surface the bind failure, received {error!r}")
                else:
                    self.fail("Startup did not surface the bind failure")
                self.assertEqual(fixture.output.getvalue(), "")
                self.assertEqual(fixture.started, [])
                self.assertTrue(all(server.closed for server in fixture.datagrams))

    def test_ready_receivers_use_the_synchronously_bound_socket_and_echo_first_packet(self):
        for name in ("service_maps_guest", "ipv6_guest"):
            with self.subTest(name=name), Fixture(name, exchange=True).installed() as fixture:
                fixture.module.main()
                self.assertTrue(all(len(bound) == fixture.expected and all(bound)
                                    for bound in fixture.start_bindings),
                                "Endpoint thread started before all UDP sockets were bound")
                calls = [args for target, args in fixture.started if target is fixture.module.udp]
                self.assertTrue(all(len(args) == 1 and isinstance(args[0], Datagram) for args in calls),
                                "UDP receiver must receive its already-bound socket")
                receivers = [args[0] for args in calls]
                self.assertEqual(receivers, fixture.datagrams)
                if name == "service_maps_guest":
                    self.assertIs(fixture.module.UDP_SERVER, receivers[0])
                else:
                    self.assertEqual({entry[0] for entry in fixture.module.UDP.values()}, set(receivers))
                self.assertEqual(fixture.failures, [])
                self.assertTrue(all(server.closed for server in fixture.datagrams))


if __name__ == "__main__":
    unittest.main()
