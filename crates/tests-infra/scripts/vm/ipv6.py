"""Run IPv6 acceptance in a private host network namespace with real KVM guests."""
from progress import case, run
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

CGROUP_ROOT = Path("/sys/fs/cgroup")
RESOLVERS = Path("/etc/netns")
RESOLVER_FILES = ("resolv.conf", "nsswitch.conf")


def command(*arguments, **kwargs):
    return subprocess.run([str(value) for value in arguments], check=True,
                          capture_output=True, text=True, timeout=30, **kwargs)


def namespace_ids():
    return {kind: os.readlink(f"/proc/self/ns/{kind}") for kind in ("mnt", "net", "cgroup")}


def write_resolver(directory, nsswitch):
    (directory / "resolv.conf").write_text("nameserver 127.0.0.1\noptions timeout:1 attempts:1\n")
    # Host resolver daemons use Unix sockets outside the network namespace; use its local DNS instead.
    lines = [line for line in nsswitch.splitlines(keepends=True) if line.partition(":")[0].strip() != "hosts"]
    (directory / "nsswitch.conf").write_text("".join(lines).rstrip("\n") + "\nhosts: files dns\n")


def restore_cgroup(descriptor, host_namespaces):
    try:
        namespaces = namespace_ids()
        assert all(namespaces[kind] != host_namespaces[kind] for kind in ("mnt", "net")), \
            "cgroup restoration requires private mount and network namespaces"
        assert namespaces["cgroup"] == host_namespaces["cgroup"], "the host cgroup namespace must be preserved"
        original = os.fstat(descriptor)
        command("mount", "--make-rprivate", "/")
        previous_run = Path("/run").stat()
        command("mount", "-t", "tmpfs", "-o", "mode=0755,nosuid,nodev", "tmpfs", "/run")
        private_run = Path("/run").stat()
        assert (private_run.st_dev, private_run.st_ino) != (previous_run.st_dev, previous_run.st_ino), \
            "routing coordination requires a private /run mount"
        # ip netns exec replaces sysfs; remount the same cgroup namespace's real hierarchy beneath it.
        command("mount", "-t", "cgroup2", "-o", "nosuid,nodev,noexec", "cgroup2", CGROUP_ROOT)
        restored = CGROUP_ROOT.stat()
        assert (restored.st_dev, restored.st_ino) == (original.st_dev, original.st_ino), \
            "IPv6 namespace did not preserve the host cgroup hierarchy"
        controllers = sorted((CGROUP_ROOT / "cgroup.controllers").read_text().split())
        assert {"cpu", "memory", "pids"} <= set(controllers), "required cgroup controllers are unavailable"
        return {"device": restored.st_dev, "inode": restored.st_ino, "controllers": controllers,
                "private_run": {"device": private_run.st_dev, "inode": private_run.st_ino},
                "host_namespaces": host_namespaces, "namespaces": namespaces}
    finally:
        os.close(descriptor)


def verify(harness, direct=False, *, routing_only=False):
    assert not (direct and routing_only)
    mode = "d" if direct else "r" if routing_only else "s"
    namespace = f"fm-ipv6-{os.getpid():x}-{mode}"
    before = {name: Path(f"/proc/sys/net/{name}").read_text()
              for name in ("ipv4/ip_forward", "ipv6/conf/all/forwarding", "ipv6/conf/all/accept_ra")}
    resolver_before = {name: Path("/etc", name).read_text() for name in RESOLVER_FILES}
    host_namespaces = namespace_ids()
    original_cgroup = CGROUP_ROOT.stat()
    command("ip", "netns", "add", namespace)
    resolver_directory = RESOLVERS / namespace
    resolver_created = False
    descriptor = None
    environment = dict(os.environ, FIREMAGE_TEST_BINARY=str(harness.binary),
                       FIREMAGE_TEST_FIXTURES=str(harness.fixtures),
                       FIREMAGE_CI_RESULTS_DIR=str(harness.results / ("ipv6-direct" if direct else "routing" if routing_only else "ipv6")))
    failure = None
    try:
        resolver_directory.mkdir(parents=True)
        resolver_created = True
        write_resolver(resolver_directory, resolver_before["nsswitch.conf"])
        descriptor = os.open(CGROUP_ROOT, os.O_PATH | os.O_DIRECTORY | os.O_CLOEXEC)
        command("ip", "-n", namespace, "link", "set", "lo", "up")
        result = subprocess.run(["ip", "netns", "exec", namespace, sys.executable,
                                 "-m", "vm.ipv6", "--inner", "--direct" if direct else "--server",
                                 *(["--routing-only"] if routing_only else []),
                                 "--cgroup-fd", str(descriptor), "--host-namespaces", json.dumps(host_namespaces)],
                                cwd=Path(__file__).parent.parent, env=environment, timeout=1800,
                                pass_fds=(descriptor,))
        assert result.returncode == 0, f"IPv6 {'direct' if direct else 'server'} acceptance failed: {result.returncode}"
    except BaseException as error:
        failure = error
        raise
    finally:
        if descriptor is not None:
            os.close(descriptor)
        remaining = command("ip", "netns", "pids", namespace).stdout.split()
        for pid in remaining:
            subprocess.run(["kill", "-KILL", pid], check=False, capture_output=True, timeout=10)
        command("ip", "netns", "delete", namespace)
        if resolver_created:
            for name in RESOLVER_FILES:
                (resolver_directory / name).unlink(missing_ok=True)
            resolver_directory.rmdir()
        after = {name: Path(f"/proc/sys/net/{name}").read_text() for name in before}
        after_cgroup = CGROUP_ROOT.stat()
        cgroup_unchanged = (original_cgroup.st_dev, original_cgroup.st_ino) == (after_cgroup.st_dev, after_cgroup.st_ino)
        resolver_unchanged = all(Path("/etc", name).read_text() == value for name, value in resolver_before.items())
        evidence = {"namespace": namespace, "remaining_processes": remaining,
                    "host_sysctls_unchanged": before == after, "host_cgroup_unchanged": cgroup_unchanged,
                    "host_resolver_unchanged": resolver_unchanged,
                    "failure": str(failure) if failure else None}
        (harness.results / f"ipv6-namespace-{mode}.json").write_text(json.dumps(evidence, indent=2))
        assert before == after, "IPv6 tests changed the outer host's networking defaults"
        assert cgroup_unchanged, "IPv6 tests changed the outer host's cgroup mount"
        assert resolver_unchanged, "IPv6 tests changed the outer host's resolver configuration"
        assert namespace not in command("ip", "netns", "list").stdout.split(), "IPv6 namespace leaked"
        if failure is None:
            assert not remaining, f"IPv6 acceptance left processes behind: {remaining}"


@case("Private IPv6 namespace acceptance")
def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--inner", action="store_true", required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--direct", action="store_true")
    mode.add_argument("--server", action="store_true")
    parser.add_argument("--routing-only", action="store_true")
    parser.add_argument("--cgroup-fd", type=int, required=True)
    parser.add_argument("--host-namespaces", type=json.loads, required=True)
    arguments = parser.parse_args()
    cgroup = restore_cgroup(arguments.cgroup_fd, arguments.host_namespaces)
    results = Path(os.environ["FIREMAGE_CI_RESULTS_DIR"])
    results.mkdir(parents=True, exist_ok=True)
    (results / "ipv6-cgroup-namespace.json").write_text(json.dumps(cgroup, indent=2))
    Path("/proc/sys/net/ipv6/conf/all/forwarding").write_text("1\n")
    Path("/proc/sys/net/ipv4/ip_forward").write_text("1\n")
    from .harness import Harness
    from .ipv6_fixture import Fixture
    with Harness(listen="::1") as harness, Fixture(harness) as fixture:
        from .policy_routing import PolicyRouting
        with PolicyRouting(harness, fixture) as routing:
            if arguments.direct:
                from .ipv6_direct import verify as direct
                run("IPv6 Direct guests", direct, harness, fixture)
            elif arguments.routing_only:
                from .policy_routing_capabilities import verify as capabilities
                run("Routing capabilities", capabilities, harness)
                from .policy_routing_cases import verify as policy_routing
                run("Policy routing lifecycle and conflicts", policy_routing, harness, fixture, routing)
            else:
                from .ipv6_cases import verify as server
                run("IPv6 server guests", server, harness, fixture)
                from .ipv6_management import verify as management
                run("IPv6 management", management, harness, fixture)
    print("PASS IPv6 acceptance: private host namespace cleaned", flush=True)


if __name__ == "__main__":
    main()
