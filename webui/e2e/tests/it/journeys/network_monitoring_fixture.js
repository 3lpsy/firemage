// Browser-only fixture: the suite has no VMM, so populated network rows and a running run
// come from here. Capture transitions are simulated; Clear still reaches the server.
const vmId = arguments[0];
const runId = arguments[1];
const original = window.fetch;
const fixture = window.__networkFetch = { original, requests: [], websocketClosed: false };
const now = Date.now();
const respond = (body, status = 200) => new Response(JSON.stringify(body), {
    status, headers: { "content-type": "application/json" },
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
    event(9, "http", {at:now-4000,host:"events.example.com",dst_port:443,method:"GET",path:"/stream?token",status:101,
        rule:"events-api", bytes_in:1024,bytes_out:128,duration_ms:4000,
        headers:{upgrade:"websocket","sec-websocket-protocol":"<redacted>",authorization:"<redacted>"},
        detail:{protocol:"websocket",upstream:{mode:"direct"},websocket:{session_id:"173284b1-97eb-49ee-baba-751d2d0ed40f",state:"open",revision:1,started_at_ms:now-4000,updated_at_ms:now}}}),
    event(10, "http", {host:"denied.example.com",method:"GET",path:"/stream",verdict:"denied",reason:"WebSockets disabled",detail:{protocol:"websocket"}}),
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
    id: runId, number: 2, state: "running", exit_code: null, error: null, started_at: Math.floor(now / 1000) - 600,
    finished_at: null, overrides: null, disk_bytes: 8589934592,
    disk_usage: {capacity_bytes: 8589934592, allocated_bytes: 2058564403, used_bytes: 125829120, shared_bytes: 1932735283}, network_rows: 12408, network_bytes: 4300000,
};
// An older, finished run for the run picker; its rows live on the real server (none).
const older = {
    id: arguments[2], number: 1, state: "stopped", exit_code: 0, error: null, started_at: Math.floor(now / 1000) - 7200,
    finished_at: Math.floor(now / 1000) - 6600, overrides: null, disk_bytes: 8589934592,
    disk_usage: {capacity_bytes: 8589934592, allocated_bytes: 100663296, used_bytes: null, shared_bytes: null}, network_rows: 0, network_bytes: 0,
};
window.fetch = async function(input, init) {
    const url = new URL(typeof input === "string" ? input : input.url, location.origin);
    const method = init?.method || input.method || "GET";
    const body = init?.body ?? (input instanceof Request && method !== "GET" ? await input.clone().text() : undefined);
    fixture.requests.push({ method, path: url.pathname, search: url.search, body });
    if (method === "PATCH" && url.pathname === `/v1/vms/${vmId}/monitoring`) {
        const value = JSON.parse(body);
        summary.enabled = value.network;
        summary.level = value.level;
        summary.active = value.network;
        return Promise.resolve(respond({}));
    }
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/network`) {
        if (fixture.cursorPages && url.searchParams.get('run') === older.id) {
            if (url.searchParams.has('before')) {
                if (fixture.failPage) return respond({error:'Network page unavailable'}, 503);
                return respond({events:[event(1, 'flow', {host:'page-two.example'})], next_before:null, resource_total:1000});
            }
            const size = Number(url.searchParams.get('limit') || 25);
            return respond({events:Array.from({length:size}, (_, i) => event(2000-i, 'flow', {host:`page-one-${i}.example`})),
                next_before:2001-size, resource_total:1000});
        }
        const kinds = (url.searchParams.get("kind") || "").split(",").filter(Boolean);
        const verdict = url.searchParams.get("verdict");
        const protocol = url.searchParams.get("protocol");
        const websocket = events.find(e => e.id === 9);
        if (fixture.websocketClosed) {
            websocket.detail.websocket = {...websocket.detail.websocket,state:"closed",revision:2,termination:"idle_timeout",updated_at_ms:now+30000};
            websocket.bytes_in=8192;websocket.bytes_out=512;websocket.duration_ms=34000;
        }
        const rows = events.filter(e => (!kinds.length || kinds.includes(e.kind) || e.kind === "marker")
            && (!verdict || e.kind === "marker" || e.verdict === verdict))
            .filter(e => !protocol || (e.kind === "http" && (e.detail?.protocol === "websocket" ? "websocket" : "http") === protocol));
        return Promise.resolve(respond({ events: rows, next_before: null, total: rows.length }));
    }
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/network/summary`) return Promise.resolve(respond(summary));
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}/runs`) {
        return fixture.failRuns ? respond({error:'Run history unavailable'}, 503) : respond({runs:[run, older]});
    }
    if (method === "GET" && /^\/v1\/networks\/[^/]+\/traffic$/.test(url.pathname)) {
        return Promise.resolve(respond({
            network: "mon-net", since: Number(url.searchParams.get("since")), until: Number(url.searchParams.get("until")),
            vms: [
                { id: vmId, name: "mon-job", bytes_in: 4404019, bytes_out: 91544, denied: 318, rows: 12408, run: { number: 3, state: "running" }, monitoring: "metadata" },
                { id: "5b0e7c41-2d9a-4f63-8c1e-7a3f9d2b6e10", name: "mon-quiet", bytes_in: 0, bytes_out: 0, denied: 8, rows: 0 },
            ],
            top_destinations: [["model.example.com", 4300000], ["db.internal", 1558322]], denied: 318,
        }));
    }
    const response = await original.call(window, input, init);
    if (method === "GET" && url.pathname === `/v1/vms/${vmId}` && response.ok) {
        const vm = await response.json();
        vm.state = "running";
        return respond(vm);
    }
    return response;
};
