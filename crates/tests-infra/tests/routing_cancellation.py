"""Real descriptors, pidfds and sockets exercise the cancellation fixture's admission boundary."""
import contextlib
import fcntl
import http.client
import io
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import policy_routing_cancellation as cancellation
from vm import policy_routing_cases as cases
from vm import policy_routing_conflicts, policy_routing_legacy, policy_routing_lifecycle
from vm import policy_routing_pending, policy_routing_recovery
from routing_fixtures import fixture

VM = "01234567-89ab-cdef-0123-456789abcdef"
VMM = """
import socket,sys
channel=socket.socket(socket.AF_UNIX);channel.bind(sys.argv[1]);channel.listen()
print('READY',flush=True)
while True:
 connection,_=channel.accept();connection.close()
"""
SERVER = """
import fcntl,os,pathlib,signal,socket,sys
root=pathlib.Path(sys.argv[1]);pid=int(sys.argv[2]);admit=sys.argv[3]=='yes'
listener=socket.socket();listener.bind(('127.0.0.1',0));listener.listen()
print(listener.getsockname()[1],flush=True)
channel,_=listener.accept();stream=channel.makefile('rb')
assert stream.readline().startswith(b'POST ')
length=0
while True:
 line=stream.readline()
 if line==b'\\r\\n':break
 if line.lower().startswith(b'content-length:'):length=int(line.split(b':',1)[1])
assert stream.read(length)==b'{"action": "stop"}'
if admit:
 os.kill(pid,signal.SIGTERM)
 with (root/'lock').open('r+') as held:fcntl.flock(held,fcntl.LOCK_EX)
 assert channel.recv(1)==b''
 (root/'disconnected').write_text('yes');(root/'settled').write_text('yes')
else:
 channel.sendall(b'HTTP/1.1 400 Bad Request\\r\\nContent-Length: 16\\r\\nConnection: close\\r\\n\\r\\nadmission denied')
channel.close();stream.close()
while True:signal.pause()
"""


def started(arguments, **kwargs):
    process = subprocess.Popen(arguments, stdout=subprocess.PIPE, text=True, **kwargs)
    try:
        assert select.select([process.stdout], [], [], 5)[0], "native fixture subprocess did not become ready"
        return process, process.stdout.readline().strip()
    except BaseException:
        process.terminate()
        process.wait(timeout=5)
        process.stdout.close()
        raise


class CancellationAdmission(unittest.TestCase):
    def test_predecessor_at_process_mutex_is_rejected_before_disconnecting_a_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "lock"
            path.write_text("")
            identity = path.stat().st_dev, path.stat().st_ino
            mutex, opened, stopped = threading.Lock(), threading.Event(), threading.Event()
            holder, ready = started([sys.executable, "-c",
                "import fcntl,sys;held=open(sys.argv[1],'r+');fcntl.flock(held,fcntl.LOCK_EX);"
                "print('READY',flush=True);sys.stdin.readline()", str(path)], stdin=subprocess.PIPE)
            def predecessor():
                with mutex, path.open("r+") as pending:
                    opened.set()
                    fcntl.flock(pending, fcntl.LOCK_EX)
            worker, queued = threading.Thread(target=predecessor), None
            try:
                self.assertEqual(ready, "READY")
                cancellation.ensure_idle_descriptors(os.getpid(), identity)
                worker.start()
                self.assertTrue(opened.wait(2))
                before = cancellation.lock_descriptors(os.getpid(), identity)
                self.assertEqual(len(before), 1, "only the queued predecessor is visible in the inspected PID")
                def stop():
                    with mutex:
                        stopped.set()
                queued = threading.Thread(target=stop)
                queued.start()
                self.assertFalse(stopped.wait(0.1))
                self.assertEqual(cancellation.lock_descriptors(os.getpid(), identity), before)
                with self.assertRaisesRegex(AssertionError, "predecessor already admitted"):
                    cancellation.ensure_idle_descriptors(os.getpid(), identity)
            finally:
                holder.terminate()
                holder.wait(timeout=5)
                holder.stdin.close()
                holder.stdout.close()
                if worker.ident is not None:
                    worker.join(2)
                if queued:
                    queued.join(2)
            self.assertFalse(worker.is_alive())
            self.assertTrue(stopped.is_set())

    def test_reused_descriptor_is_observed_and_original_pidfd_stays_exited(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "lock"
            path.write_text("")
            identity = path.stat().st_dev, path.stat().st_ino
            first = os.open(path, os.O_RDWR)
            os.close(first)
            cancellation.ensure_idle_descriptors(os.getpid(), identity)
            second = os.open(path, os.O_RDWR)
            try:
                self.assertEqual(second, first)
                self.assertIn(str(second), cancellation.lock_descriptors(os.getpid(), identity))
            finally:
                os.close(second)
            original = subprocess.Popen([sys.executable, "-c", "import signal;signal.pause()"])
            descriptor = os.pidfd_open(original.pid)
            try:
                self.assertFalse(cancellation.is_exited(descriptor))
                original.terminate()
                original.wait(timeout=5)
                self.assertTrue(cancellation.is_exited(descriptor))
                replacement = subprocess.Popen([sys.executable, "-c", "import signal;signal.pause()"])
                try:
                    self.assertTrue(cancellation.is_exited(descriptor))
                finally:
                    replacement.terminate()
                    replacement.wait(timeout=5)
            finally:
                os.close(descriptor)
                if original.poll() is None:
                    original.kill()
                    original.wait(timeout=5)

    def test_real_request_disconnect_retains_inode_after_exact_vmm_death_until_unlock(self):
        self.drive(True)

    def test_rejected_admission_preserves_bounded_current_failure_evidence(self):
        self.drive(False)

    def drive(self, admit):
        events, processes = [], []
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / "lock"
            path.write_text("")
            api = root / "jailer/firecracker" / VM / "root/api.sock"
            api.parent.mkdir(parents=True)
            try:
                vmm, ready = started([sys.executable, "-c", VMM, str(api)])
                processes.append(vmm)
                self.assertEqual(ready, "READY")
                server, port = started([sys.executable, "-c", SERVER, str(root), str(vmm.pid), "yes" if admit else "no"])
                processes.append(server)
                maps = ["control"]
                harness = SimpleNamespace(data=root, results=root, server=server, listen="127.0.0.1",
                    port=int(port), context=None, token="native-fixture", route_table=61822)
                class Guest:
                    def __init__(self, *_args, **_kwargs):
                        self.vm, self.maps = VM, maps
                        self.attachment = {"address": "192.0.2.2", "address6": "2001:db8::2"}
                    def remove(self, identifier):
                        events.append("remove-control")
                        self.maps.remove(identifier)
                    def close(self):
                        events.append("close")
                    def start(self):
                        raise AssertionError("Service readiness must not run")
                def action(_vm, operation, **_kwargs):
                    events.append(operation)
                    self.assertFalse(maps)
                    if operation == "stop":
                        cancellation.wait_for("native mutation", lambda: (root / "settled").exists(), timeout=3)
                    return {"state": "running" if operation in ("start", "refresh") else "stopped", "error": None}
                def request(_method, route):
                    return [] if route == "/v1/service-maps" else [{"id": VM, "state": "running"}]
                harness.action, harness.request = action, request
                harness.console = lambda _vm: "FIREMAGE_IPV6_READY"
                original_wait = cancellation.wait_for
                def wait(description, predicate, timeout=90):
                    if not admit and description == "network mutation opened held coordination inode":
                        timeout = 0.3
                    return original_wait(description, predicate, timeout)
                with patch.object(cancellation, "Guest", Guest), \
                        patch.object(cancellation, "coordination_path", return_value=path), \
                        patch.object(cancellation, "rows", return_value=[]), \
                        patch.object(cancellation, "wait_for", wait), \
                        patch.object(cancellation.http.client, "HTTPSConnection", side_effect=lambda host, port, **kwargs:
                                     http.client.HTTPConnection(host, port, timeout=kwargs["timeout"])), \
                        contextlib.redirect_stdout(io.StringIO()):
                    if admit:
                        cancellation.verify(harness, None)
                    else:
                        with self.assertRaisesRegex(AssertionError, "network mutation opened"):
                            cancellation.verify(harness, None)
                report = json.loads((root / "routing-cancellation.json").read_text())
                self.assertEqual(events[:3], ["remove-control", "start", "refresh"])
                self.assertEqual(events[-1], "close")
                self.assertEqual(report["observations"]["held"]["descriptor_count"], 0)
                if admit:
                    self.assertEqual(report["stage"], "complete")
                    self.assertEqual((root / "disconnected").read_text(), "yes")
                    self.assertTrue(report["observations"]["admitted"]["vmm_exited"])
                    self.assertGreater(report["observations"]["disconnected"]["descriptor_count"], 0)
                    self.assertEqual(report["observations"]["settled"]["descriptor_count"], 0)
                else:
                    self.assertEqual(report["stage"], "admission")
                    self.assertEqual(report["observations"]["admitted"]["descriptor_count"], 0)
                    self.assertFalse(report["observations"]["admitted"]["vmm_exited"])
                    self.assertEqual(report["http_response"], {"status": 400, "body": "admission denied"})
                    self.assertIn("error", report)
            finally:
                for process in reversed(processes):
                    if process.poll() is None:
                        process.terminate()
                    process.wait(timeout=5)
                    if process.stdout:
                        process.stdout.close()


class RoutingCallOrder(unittest.TestCase):
    def test_cancellation_runs_only_after_all_survivors_and_catalog_are_retired(self):
        value, live, events = fixture(), set(), []
        harness = SimpleNamespace(stop_server=lambda: None, start_server=lambda: None)
        class Guest:
            def __init__(self, *_args, **_kwargs):
                self.vm = str(len(live))
                live.add(self.vm)
            def start(self): pass
            def ready(self): return True
            def call(self, _action): return {"token": self.vm}
            def close(self):
                live.remove(self.vm)
                events.append("close")
        def request(method, _path, _body=None):
            if method == "POST":return {"id": "catalog"}
            if method == "DELETE":events.append("delete-catalog")
        harness.request = request
        def cancel(*_args):
            self.assertFalse(live)
            self.assertEqual(events[-1], "delete-catalog")
            events.append("cancel")
        with contextlib.ExitStack() as patches:
            for module in (policy_routing_legacy, policy_routing_lifecycle, policy_routing_conflicts,
                           policy_routing_recovery, policy_routing_pending):
                patches.enter_context(patch.object(module, "verify"))
            patches.enter_context(patch.object(cases, "Guest", Guest))
            patches.enter_context(patch.object(cases, "probe"))
            patches.enter_context(patch.object(cases, "changed_route"))
            patches.enter_context(patch.object(cancellation, "verify", side_effect=cancel))
            patches.enter_context(contextlib.redirect_stdout(io.StringIO()))
            cases.verify(harness, value, SimpleNamespace(assert_guest=lambda _guest: None))
        self.assertEqual(events, ["close", "close", "close", "delete-catalog", "cancel"])


if __name__ == "__main__":
    unittest.main()
