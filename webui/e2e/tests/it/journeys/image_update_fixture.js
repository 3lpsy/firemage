// Hold image actions so browser tests can inspect progress, closure and revision failures.
if (window.__imageUpdate) window.fetch = window.__imageUpdate.original;
const vm = arguments[0], original = window.fetch;
const state = window.__imageUpdate = { vm, original, calls: [] };
window.fetch = async (input, init) => {
    const request = input instanceof Request ? input : new Request(input, init);
    const path = new URL(request.url).pathname;
    const json = (value, status = 200) => new Response(JSON.stringify(value), {
        status, headers: { 'Content-Type': 'application/json' },
    });
    if (path === `/v1/vms/${vm.id}` && request.method === 'GET') return json(state.vm);
    if (path === `/v1/vms/${vm.id}/actions` && request.method === 'POST') {
        const body = JSON.parse(await request.clone().text());
        state.calls.push({ body, revision: request.headers.get('If-Match') });
        if (body.action === 'rebuild') {
            state.vm.maintenance_operation = { id: `operation-${state.calls.length}`, kind: vm.spec.kind === 'job' ? 'refresh-base' : 'rebuild', phase: 'preparing' };
            return new Promise(resolve => {
                state.finish = (status = 200) => {
                    delete state.finish;
                    if (status === 200) {
                        state.vm.spec.rootfs = body.rootfs;
                        state.vm.maintenance_operation.phase = 'complete';
                        resolve(json(state.vm));
                    } else {
                        state.vm.maintenance_operation.phase = 'failed';
                        resolve(json({ error: 'VM configuration changed; reload before saving' }, status));
                    }
                };
            });
        }
    }
    return original(input, init);
};
