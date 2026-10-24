"""Controlled dual-family origins and a routed lower-MTU IPv6 path."""
import contextlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys

from .harness import wait_for
from .ipv6 import command
from .service_maps_fixture import certificates, guest_disk
from .ipv6_proxy_hosts import Dns, Running


class Fixture:
    def __init__(self, harness):
        self.harness = harness
        self.tag = f"{os.getpid():x}"
        self.router, self.origin = f"fm6r-{self.tag}", f"fm6o-{self.tag}"
        self.host_link, self.router_link = f"f6h{self.tag}"[:15], f"f6r{self.tag}"[:15]
        self.prefix = f"fd6e:{secrets.randbelow(65535) + 1:x}:{secrets.randbelow(65535) + 1:x}"
        self.host6, self.router6 = f"{self.prefix}:1::1", f"{self.prefix}:1::2"
        self.origin6 = f"{self.prefix}:2::2"
        self.host_ptb6 = f"{self.prefix}:2::3"
        self.router_origin6 = f"{self.prefix}:2::1"
        self.host4, self.origin4 = "198.18.253.1", "198.18.253.2"
        self.gateway6, self.gateway4 = f"{self.prefix}:10::1", "198.19.253.1"
        self.pool6, self.pool4 = f"{self.prefix}:10::/64", "198.19.253.0/24"
        self.port, self.tls_port, self.echo_port, self.bulk_port, self.udp_port = 18080, 18443, 18022, 18023, 18053
        self.processes, self.logs = [], []
        self.namespaces = []
        self.dns = None
        self.previous_policy = harness.env["FIREMAGE_SERVICE_MAP_POLICY"]
        self.cert = certificates(harness)
        self.origin_cert, self.origin_key = self._certificate()
        self.disk = guest_disk(harness)

    def _certificate(self):
        cert, key, request = [self.harness.directory / f"ipv6-origin.{suffix}" for suffix in ("pem", "key", "csr")]
        command("openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=IPv6 acceptance origin",
                "-keyout", key, "-out", request)
        extensions = self.harness.directory / "ipv6-origin.ext"
        extensions.write_text(f"subjectAltName=IP:{self.host4},IP:{self.host6},IP:{self.origin6},IP:127.0.0.1,IP:::1\n"
                              "basicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n")
        command("openssl", "x509", "-req", "-in", request, "-CA", self.cert["ca"],
                "-CAkey", self.cert["ca"].parent / "ca-key.pem", "-CAcreateserial", "-days", "1",
                "-extfile", extensions, "-out", cert)
        return cert, key

    def __enter__(self):
        try:
            self._network()
            self._origins()
            self.dns = Running(Dns(self))
            self.dns.__enter__()
            self.harness.env["FIREMAGE_SERVICE_MAP_POLICY"] = self.previous_policy.replace(
                'addresses=["127.0.0.1/32"]', 'addresses=["127.0.0.1/32","::1/128"]')
            self.harness.stop_server()
            self.harness.start_server()
            for name, key in (("service-cert", "cert"), ("service-key", "key"), ("service-ca", "ca")):
                self.harness.request("PUT", f"/v1/secrets/{name}", {"value": self.cert[key].read_text()})
            self.harness.request("PUT", "/v1/secrets/ipv6-egress-key", {"value": "ipv6-fixture-credential"})
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def _network(self):
        for namespace in (self.router, self.origin):
            command("ip", "netns", "add", namespace)
            self.namespaces.append(namespace)
            command("ip", "-n", namespace, "link", "set", "lo", "up")
        command("ip", "link", "add", self.host_link, "type", "veth", "peer", "name", self.router_link)
        command("ip", "link", "set", self.router_link, "netns", self.router)
        command("ip", "addr", "add", f"{self.host4}/32", "dev", "lo")
        command("ip", "-6", "addr", "add", f"{self.host6}/64", "dev", self.host_link, "nodad")
        command("ip", "link", "set", self.host_link, "up")
        command("ip", "-n", self.router, "-6", "addr", "add", f"{self.router6}/64", "dev", self.router_link, "nodad")
        command("ip", "-n", self.router, "link", "set", self.router_link, "up")
        command("ip", "-n", self.router, "link", "add", "origin", "type", "veth", "peer", "name", "remote")
        command("ip", "-n", self.router, "link", "set", "remote", "netns", self.origin)
        for namespace, interface, address in ((self.router, "origin", self.router_origin6), (self.origin, "remote", self.origin6)):
            command("ip", "-n", namespace, "-6", "addr", "add", f"{address}/64", "dev", interface, "nodad")
            command("ip", "-n", namespace, "link", "set", interface, "up")
        command("ip", "-n", self.origin, "addr", "add", f"{self.origin4}/32", "dev", "lo")
        command("ip", "-n", self.origin, "-6", "addr", "add", f"{self.host_ptb6}/128", "dev", "remote", "nodad")
        command("ip", "-n", self.router, "link", "set", "origin", "mtu", "1280")
        command("ip", "netns", "exec", self.router, "sysctl", "-qw", "net.ipv6.conf.all.forwarding=1")
        command("ip", "-6", "route", "add", f"{self.prefix}:2::/64", "via", self.router6, "dev", self.host_link)
        command("ip", "-6", "route", "add", f"{self.host_ptb6}/128", "via", self.router6, "dev", self.host_link, "mtu", "1280")
        command("ip", "-n", self.router, "-6", "route", "add", self.pool6, "via", self.host6, "dev", self.router_link)
        command("ip", "-n", self.origin, "-6", "route", "add", "default", "via", self.router_origin6, "dev", "remote")

    def _origins(self):
        script = Path(__file__).with_name("ipv6_origin.py")
        for name, namespace, addresses in (("local", None, [self.host4, self.host6]),
                                            ("routed", self.origin, [self.origin6, self.host_ptb6])):
            log = (self.harness.results / f"ipv6-origin-{name}.log").open("w+")
            self.logs.append(log)
            arguments = [sys.executable, script, json.dumps(addresses), self.origin_cert, self.origin_key]
            if namespace:
                arguments = ["ip", "netns", "exec", namespace] + arguments
            process = subprocess.Popen([str(value) for value in arguments], stdout=log, stderr=log)
            self.processes.append(process)
            wait_for(f"{name} IPv6 origins", lambda process=process, log=log: self._ready(process, log))

    @staticmethod
    def _ready(process, log):
        assert process.poll() is None, Path(log.name).read_text()
        return "IPV6_ORIGINS_READY" in Path(log.name).read_text()

    def network(self, name, dual=False, mode="isolated", ipv4_only=False):
        value = {"name": name, "subnet6": self.pool6, "gateway6": self.gateway6, "policy": {"mode": mode}}
        if dual or ipv4_only:
            value.update(subnet=self.pool4, gateway=self.gateway4)
        if ipv4_only:
            value.pop("subnet6")
            value.pop("gateway6")
        self.harness.request("POST", "/v1/networks", value)
        self.harness.networks.append(name)
        return value

    def policy(self):
        hosts = ((self.host4, 32), (self.host6, 128))
        rules = [{"connection": {"route": {"mode": "direct"}}, "scheme": scheme, "host": host, "port": port, "methods": ["GET"],
                  "path_prefix": "/allowed", "allowed_ips": [f"{host}/{prefix}"],
                  "headers": {"Authorization": {"secret": "ipv6-egress-key", "prefix": "Bearer "}}}
                 for host, prefix in hosts for scheme, port in (("http", self.port), ("https", self.tls_port))]
        return {"http": {"port": 3128, "rules": rules, "upstream_ca_pem": self.cert["ca"].read_text()},
                "tunnels": [{"connection": {"route": {"mode": "direct"}}, "name": f"echo-{family}", "listen_port": 19090 + index,
                             "target_host": host, "target_port": self.echo_port, "allowed_ips": [f"{host}/{prefix}"]}
                            for index, (family, (host, prefix)) in enumerate(zip(("ipv4", "ipv6"), hosts))]}

    def __exit__(self, *_):
        if self.dns:
            self.dns.__exit__()
        for process in self.processes:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=10)
        for log in self.logs:
            log.close()
        for namespace in reversed(self.namespaces):
            with contextlib.suppress(subprocess.CalledProcessError):
                command("ip", "netns", "delete", namespace)
        with contextlib.suppress(subprocess.CalledProcessError):
            command("ip", "link", "delete", self.host_link)
        with contextlib.suppress(subprocess.CalledProcessError):
            command("ip", "addr", "delete", f"{self.host4}/32", "dev", "lo")
        self.harness.env["FIREMAGE_SERVICE_MAP_POLICY"] = self.previous_policy
        links = json.loads(command("ip", "-j", "link").stdout)
        assert all(item["ifname"] != self.host_link for item in links), "IPv6 fixture link leaked"
        namespaces = command("ip", "netns", "list").stdout.split()
        assert all(name not in namespaces for name in self.namespaces), "IPv6 origin namespace leaked"
        addresses = command("ip", "-j", "address").stdout
        routes = command("ip", "-j", "-6", "route", "show", "table", "all").stdout
        neighbors = command("ip", "-j", "-6", "neigh").stdout
        assert self.prefix not in addresses + routes + neighbors, "IPv6 fixture address, route or neighbor leaked"
        assert self.host4 not in addresses, "IPv4 fixture address leaked"
        (self.harness.results / "ipv6-fixture-cleanup.json").write_text(json.dumps({
            "processes_exited": all(process.poll() is not None for process in self.processes),
            "namespaces_removed": self.namespaces, "interface_removed": self.host_link,
            "owned_addresses_routes_neighbors_removed": True}, indent=2))
