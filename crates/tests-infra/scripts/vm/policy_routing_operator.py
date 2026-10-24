"""Exact non-root capability identity and production Doctor/disposal calls."""
import json
import os
from pathlib import Path
import subprocess
import sys

UID, GROUP = 65534, 65333
CAPABILITY = 1 << 12
IDENTITY = "ROUTING_OPERATOR_IDENTITY "
PROBE = r"""
import json, os, sys
expected, group = int(sys.argv[1]), int(sys.argv[2])
status = dict(line.split(':', 1) for line in open('/proc/self/status') if ':' in line)
identity = {key: status[key].strip() for key in ('Uid', 'Gid', 'Groups', 'CapInh', 'CapPrm', 'CapEff', 'CapBnd', 'CapAmb')}
assert list(map(int, identity['Uid'].split())) == [65534] * 4, identity
assert list(map(int, identity['Gid'].split())) == [group] * 4, identity
assert list(map(int, identity['Groups'].split())) == [group], identity
assert all(int(identity[key], 16) == expected for key in ('CapInh', 'CapPrm', 'CapEff', 'CapBnd', 'CapAmb')), identity
print('ROUTING_OPERATOR_IDENTITY ' + json.dumps(identity), file=sys.stderr, flush=True)
os.execv(sys.argv[3], sys.argv[3:])
"""


def ensure_setpriv():
    try:
        subprocess.run(["setpriv", "--version"], check=True, capture_output=True, timeout=10)
    except (OSError, subprocess.SubprocessError) as error:
        raise AssertionError("Capability acceptance requires setpriv; install util-linux or regenerate the warm image") from error


class Operator:
    def __init__(self, binary, directory, evidence):
        self.binary, self.directory, self.evidence = binary, directory, evidence
        self.config = directory / "doctor.toml"
        self.config.write_text("")
        self.config.chmod(0o644)
        self.data_root = directory / "operator-state"
        self.data_root.mkdir(mode=0o700)
        os.chown(self.data_root, UID, GROUP)
        self.sequence = 0
        self.env = {"PATH": os.environ["PATH"], "HOME": str(directory / "operator-home")}

    def command(self, arguments, capable=True, group=GROUP):
        caps = "-all,+net_admin" if capable else "-all"
        return ["setpriv", f"--reuid={UID}", f"--regid={group}", f"--groups={group}",
                f"--inh-caps={caps}", f"--ambient-caps={caps}", f"--bounding-set={caps}",
                "--no-new-privs", sys.executable, "-c", PROBE,
                str(CAPABILITY if capable else 0), str(group), str(self.binary), *arguments]

    def finish(self, process, label):
        try:
            stdout, stderr = process.communicate(timeout=30)
        except BaseException:
            process.kill()
            process.wait(timeout=10)
            raise
        assert len(stdout) + len(stderr) <= 4 * 1024 * 1024, "operator output exceeds bound"
        first, separator, remainder = stderr.partition("\n")
        assert separator and first.startswith(IDENTITY), (label, process.returncode, stderr)
        self.evidence[label] = {"identity": json.loads(first.removeprefix(IDENTITY)),
                                "returncode": process.returncode, "stdout": stdout, "stderr": remainder}
        return process.returncode, stdout, remainder

    def invoke(self, label, arguments, **options):
        process = subprocess.Popen(self.command(arguments, **options), cwd=self.directory,
                                   env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        return self.finish(process, label)

    def doctor(self, label, ready, **options):
        status, output, _ = self.invoke(label, ["-c", str(self.config), "doctor", "--json",
                                               "-d", str(self.directory)], **options)
        assert status in (0, 1), (label, status, output)
        checks = {row["id"]: row for row in json.loads(output)["checks"]}
        row = checks["network-routing-lock"]
        assert row["status"] == ("ok" if ready else "fail"), (label, row)
        return row

    def data(self):
        self.sequence += 1
        path = self.data_root / f"dispose-{self.sequence}"
        path.mkdir()
        os.chown(path, UID, GROUP)
        return path

    def dispose_arguments(self, path):
        return ["direct", "-d", str(path), "--network-route-table", "61822",
                "--network-rule-priority", "100", "dispose", "--yes", "--force"]

    def dispose(self, label, succeeds, **options):
        path = self.data()
        status, _, error = self.invoke(label, self.dispose_arguments(path), **options)
        assert (status == 0) == succeeds, (label, status, error)
        assert path.exists() != succeeds, (label, "disposal did not retain failed state")
        return path
