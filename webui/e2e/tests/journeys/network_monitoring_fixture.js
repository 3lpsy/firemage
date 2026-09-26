// Browser-only fixture: the suite has no VMM, so populated network rows and a running run
// come from here. GET list/summary/traffic/runs are answered locally; everything else,
// including POST, reaches the real server. Every request is recorded for assertions.
const vmId = arguments[0];
const runId = arguments[1];
const original = window.fetch;
const fixture = window.__networkFetch = { original, requests: [] };
const now = Date.now();
const respond = body => new Response(JSON.stringify(body), {
    status: 200, headers: { "content-type": "application/json" },
});
const event = (id, kind, fields) => ({
    id, at: now - id * 7000, run: runId, kind, proto: "tcp", src: "192.0.2.2", src_port: 41800 + id,
    dst: "192.0.2.1", dst_port: 3128, host: null, method: null, path: null, status: null, rule: null,
    verdict: "allowed", reason: null, bytes_in: 0, bytes_out: 0, duration_ms: null, headers: null,
    detail: null, ...fields,
});
const events = [
    event(1, "http", { host: "model.example.com", dst_port: 443, method: "POST", path: "/v1/messages", status: 200,
        rule: "model-api", bytes_in: 39321, bytes_out: 1228, duration_ms: 412,
        headers: { authorization: "<redacted>", "content-type": "application/json", "user-agent": "reviewer/1.0" } }),
    event(2, "http", { host: "telemetry.vendor.io", dst_port: 443, method: "GET", path: "/collect", verdict: "denied",
        reason: "no matching rule", bytes_out: 310, headers: { "user-agent": "reviewer/1.0" } }),
    event(3, "flow", { host: "model.example.com", bytes_in: 39321, bytes_out: 1228, rule: "proxy-3128",
        detail: { proto_guess: "sni" } }),
    event(4, "drop", { proto: "udp", dst: "1.1.1.1", dst_port: 53, host: "telemetry.vendor.io", verdict: "denied",
        rule: "drop", bytes_out: 71, detail: { denied_packets: 3 } }),
    event(5, "marker", { verdict: "unknown", detail: { kind: "sampling", rate: 4 } }),
    event(6, "tunnel", { host: "db.internal", dst_port: 5432, bytes_in: 1468006, bytes_out: 90316, duration_ms: 60000,
        detail: { name: "postgres", target: "db.internal:5432" } }),
    event(7, "dns", { proto: "udp", dst: "1.1.1.1", dst_port: 53, host: "model.example.com", verdict: "denied",
        detail: { qtype: "A", rcode: "REFUSED", answers: [] } }),
    event(8, "marker", { verdict: "unknown", detail: { kind: "boot" } }),
];
const summary = {
    enabled: true, level: "pcap", active: true, rows: 12408, row_cap: 256000, pcap_bytes: 4300000,
    pcap_cap: 67108864, allowed_bytes: 4404019, denied_packets: 318, denied_bytes: 90214,
    by_kind: { flow: 9000, http: 3000 }, by_verdict: { allowed: 12000, denied: 408 },
    rule_counters: [{ label: "denied", packets: 318, bytes: 90214 }],
    top_hosts: [["model.example.com", 4300000]], markers: 2, first_at: now - 600000, last_at: now,
    policy: "firemage-only", detail: null,
};
const run = {
    id: runId, number: 1, state: "running", exit_code: null, error: null, started_at: Math.floor(now / 1000) - 600,
    finished_at: null, overrides: null, disk_bytes: 1048576, network_rows: 12408, network_bytes: 4300000,
};
window.fetch = function(input, init) {
    const url = new URL(typeof input === "string" ? input : input.url, location.origin);
    const method = init?.method || input.method || "GET";
    fixture.requests.push({ method, path: url.pathname, search: url.search });
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/network`) {
        const kinds = (url.searchParams.get("kind") || "").split(",").filter(Boolean);
        const verdict = url.searchParams.get("verdict");
        const rows = events.filter(e => (!kinds.length || kinds.includes(e.kind) || e.kind === "marker")
            && (!verdict || e.kind === "marker" || e.verdict === verdict));
        return Promise.resolve(respond({ events: rows, next_before: null, total: rows.length }));
    }
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/network/summary`) return Promise.resolve(respond(summary));
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/runs`) return Promise.resolve(respond({ runs: [run] }));
    if (method === "GET" && /^\/v1\/networks\/[^/]+\/traffic$/.test(url.pathname)) {
        return Promise.resolve(respond({
            network: "mon-net", since: Number(url.searchParams.get("since")), until: Number(url.searchParams.get("until")),
            vms: [{ id: vmId, name: "mon-job", bytes_in: 4404019, bytes_out: 91544, denied: 318, rows: 12408 }],
            top_destinations: [["model.example.com", 4300000], ["db.internal", 1558322]], denied: 318,
        }));
    }
    return original.call(this, input, init);
};
