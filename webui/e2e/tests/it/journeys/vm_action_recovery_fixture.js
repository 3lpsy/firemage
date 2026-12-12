// Simulate a lost lifecycle reply while authoritative reads continue to observe the VM.
const template = arguments[0], original = window.fetch.bind(window);
const response = (value, status = 200) => new Response(JSON.stringify(value), {
    status, headers: {'Content-Type': 'application/json'},
});
const state = window.__actionRecovery = {
    vmState: 'stopped', failReads: false, rejectAction: false, mutations: 0,
    holdRefresh: false, finishRefresh: null, lateReplies: 0, lateBodies: 0, job: false,
    restore() { window.fetch = original; },
};
window.fetch = async (input, init = {}) => {
    const url = new URL(typeof input === 'string' ? input : input.url, location.origin);
    const method = init.method || input.method || 'GET';
    if (url.pathname === `/v1/vms/${template.id}/actions` && method === 'POST') {
        state.mutations++;
        if (state.holdRefresh) {
            const body = JSON.parse(init.body ?? await input.clone().text());
            if (body.action === 'start') {
                state.vmState = 'starting';
                return new Promise(resolve => {
                    state.finishRefresh = () => {
                        const reply = response({error: 'asset refresh cancelled'}, 400);
                        const text = reply.text.bind(reply);
                        reply.text = async () => {
                            const value = await text();
                            state.lateBodies++;
                            return value;
                        };
                        resolve(reply);
                    };
                }).then(reply => {
                    state.lateReplies++;
                    return reply;
                });
            }
            if (body.action === 'stop') {
                state.vmState = 'stopped';
                return response({...template, state: state.vmState, error: null});
            }
            throw Error('unexpected action while refreshing assets');
        }
        if (state.rejectAction) {
            state.vmState = 'paused';
            return response({error: 'Lifecycle action rejected by server'}, 400);
        }
        state.vmState = 'starting';
        throw new TypeError('NetworkError when attempting to fetch resource.');
    }
    if (url.pathname === `/v1/vms/${template.id}` && method === 'GET') {
        if (state.failReads) throw new TypeError('NetworkError when attempting to fetch resource.');
        const spec = {...template.spec, kind: state.job ? 'job' : template.spec.kind};
        return response({...template, spec, state: state.vmState, error: null});
    }
    if (url.pathname === `/v1/vms/${template.id}/runs` && method === 'GET' && state.job) {
        return response({runs: []});
    }
    return original(input, init);
};
history.pushState(null, '', `/vms/${template.id}/overview`);
window.dispatchEvent(new PopStateEvent('popstate'));
