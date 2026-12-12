// Browser-only mount observations. The fixture never starts a guest or mutates mount data.
const vm = arguments[0], original = window.fetch.bind(window), mount = vm.spec.mounts[0];
const token = '11111111-1111-4111-8111-111111111111', completed = 1800000000000;
const response = (value, status = 200) => new Response(JSON.stringify(value), {status, headers: {'Content-Type': 'application/json'}});
const issue = {side: 'source', path: 'sample.txt', code: 'permission-denied', message: 'Permission denied reading sample.txt.'};
let calls = 0, observer, initial, observedCalls, details, changed = false;
const row = () => document.querySelector('.vm-attached-files tbody tr');
const rect = () => {const r = row()?.getBoundingClientRect(); return r && [r.x, r.y, r.width, r.height];};
const state = window.__mountStatusFixture = {
    mode: 'idle', retained: false, resolved: false, diagnosticsError: false, statusError: false,
    observe() {
        initial = rect(); observedCalls = calls; changed = false;
        details = document.querySelector('.vm-attached-files .mount-detail-row');
        row().querySelector('button').focus();
        observer = new MutationObserver(() => {
            const r = rect();
            if (!row()?.textContent.includes('Ready') || r?.some((n, i) => Math.abs(n - initial[i]) > 1)) changed = true;
        });
        observer.observe(row(), {subtree: true, childList: true, characterData: true});
    },
    stable() {
        observer?.disconnect();
        return calls >= observedCalls + 2 && !changed
            && details === document.querySelector('.vm-attached-files .mount-detail-row')
            && row()?.querySelector('button')?.getAttribute('aria-expanded') === 'true'
            && document.activeElement === row()?.querySelector('button');
    },
    restore() {observer?.disconnect(); window.fetch = original;},
};
window.fetch = async (input, options = {}) => {
    const path = new URL(typeof input === 'string' ? input : input.url, location.origin).pathname;
    if (path === `/v1/vms/${vm.id}`) return response({...vm, state: 'running'});
    if (path === `/v1/vms/${vm.id}/mounts/status`) {
        calls++;
        if (state.statusError) return response({error: 'Temporary mount status failure'}, 503);
        const health = state.mode === 'failed' ? 'failed' : state.mode === 'retrying' ? 'retrying'
            : state.mode === 'transfer' ? 'syncing' : calls % 2 ? 'syncing' : 'healthy';
        return response({availability: 'current', phase: 'active', run_token: token, mounts: [{
            mount_id: mount.mount_id, guest_path: mount.guest_path, boot_startup: 'background', startup: 'background',
            run_token: token, binding_generation: state.mode === 'retrying' ? 2 : 1, initial: 'complete', health,
            completed_revision: 12, completed_at_ms: completed,
            error: state.mode === 'failed' ? {code: 'binding-unavailable', message: 'Mount binding is unavailable.'} : null,
        }]});
    }
    if (path === `/v1/vms/${vm.id}/mounts/diagnostics`) {
        if (state.diagnosticsError) return response({error: 'Temporary mount diagnostics failure'}, 503);
        return response([{mount_id: mount.mount_id, current: {
            observed_at_ms: completed + calls * 1000,
            activity: state.mode === 'retrying' ? null : {
                phase: state.mode === 'transfer' ? 'applying' : 'scanning-source', entries_scanned: 12,
                bytes_hashed: 0, bytes_staged: 4096, bytes_transferred: state.mode === 'transfer' ? 1024 : 0,
                operations_completed: state.mode === 'transfer' ? 2 : 0,
                operations_total: state.mode === 'transfer' ? 8 : null, elapsed_ms: 1000, budget_remaining_ms: 29000,
            },
            error: state.mode === 'failed' ? 'Source file could not be read.' : null,
            issues: state.mode === 'failed' ? [issue] : [], issues_truncated: false, scan_complete: state.mode === 'idle',
        }, retained: state.retained ? [{issue, first_seen_ms: completed, last_seen_ms: completed,
            resolved_at_ms: state.resolved ? completed + 1000 : null}] : [], retained_truncated: state.resolved}]);
    }
    return original(input, options);
};
