const original = window.fetch.bind(window);
window.__updater = {
    available: false, running: true, installed: false, installs: 0, resultReads: 0,
    notes: '# Release\n- Signed updates\n<script>window.__unsafeNotes=true</script>',
};
window.fetch = async (input, init) => {
    const url = new URL(typeof input === 'string' ? input : input.url, location.href);
    const state = window.__updater;
    const response = body => new Response(JSON.stringify(body), {
        status: 200, headers: {'Content-Type': 'application/json'},
    });
    if (url.pathname === '/v1/host/updates/check' || url.pathname === '/v1/host/updates/status') {
        let outcome = null;
        if (state.installed) {
            outcome = state.resultReads++ === 0
                ? {version: '0.0.1', phase: 'failed', message: 'An older update failed.'}
                : {version: '99.0.0', phase: 'complete', message: 'Firemage updated successfully.'};
        }
        return response({
            available: state.available, release_id: 'a'.repeat(64),
            current_version: '0.1.0', version: '99.0.0', notes: state.notes,
            releases_url: 'https://example.test/releases', last_update: outcome,
            blocked: state.running ? ['Stop every VM before updating Firemage.'] : [],
        });
    }
    if (url.pathname === '/v1/host/updates/install') {
        state.installs++;
        state.installed = true;
        throw new TypeError('simulated response loss during restart');
    }
    if (url.pathname === '/v1/host' && state.installed) return response({version: '99.0.0'});
    return original(input, init);
};
