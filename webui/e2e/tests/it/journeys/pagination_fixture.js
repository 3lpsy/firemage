// Serve a bounded catalog and external lifecycle observations without starting VMs.
const template = arguments[0], original = window.fetch.bind(window);
const previousSize = localStorage.getItem('firemage.table-page-size');
localStorage.setItem('firemage.table-page-size', '10');
const response = (value, status = 200) => new Response(JSON.stringify(value), {status, headers: {'Content-Type': 'application/json'}});
const state = window.__paginationFixture = {
    count: 9, requests: [], selectedError: false, vmState: 'running', phase: null, shutdown: null, mutations: 0,
    restore() {
        window.fetch = original;
        if (previousSize === null) localStorage.removeItem('firemage.table-page-size');
        else localStorage.setItem('firemage.table-page-size', previousSize);
    },
};
const vm = index => ({...template,
    id: index === 1 ? template.id : `22222222-2222-4222-8222-${String(index).padStart(12, '0')}`,
    spec: {...template.spec, name: `paged-vm-${String(index).padStart(3, '0')}`},
    state: index === 1 ? state.vmState : 'stopped', error: null,
    shutdown_operation: index === 1 && state.shutdown ? {
        id: '44444444-4444-4444-8444-444444444444', requested_at_ms: 1800000000000, phase: state.shutdown,
    } : null,
    stop_operation: index === 1 && state.phase ? {
        id: '33333333-3333-4333-8333-333333333333', started_at_ms: 1800000000000, phase: state.phase,
    } : null,
});
window.fetch = async (input, init = {}) => {
    const url = new URL(typeof input === 'string' ? input : input.url, location.origin);
    const method = init.method || input.method || 'GET';
    if (method !== 'GET' && url.pathname.startsWith(`/v1/vms/${template.id}`)) {
        state.mutations++;
        return response({error: 'Lifecycle fixture is read-only'}, 405);
    }
    if (url.pathname === '/v1/vms/page') {
        const requested = Number(url.searchParams.get('page') || 1);
        const per_page = Number(url.searchParams.get('per_page') || 10);
        const search = (url.searchParams.get('search') || '').toLowerCase();
        const filter = url.searchParams.get('state'), kind = url.searchParams.get('kind');
        const all = Array.from({length: state.count}, (_, i) => vm(i + 1));
        const rows = all.filter(row => row.spec.name.includes(search) && (!filter || row.state === filter)
            && (!kind || (row.spec.kind || 'persistent') === kind));
        const page = Math.min(requested, Math.max(1, Math.ceil(rows.length / per_page)));
        state.requests.push({page: requested, per_page, search});
        return response({items: rows.slice((page - 1) * per_page, page * per_page), page, per_page,
            total: rows.length, resource_total: all.length,
            summary: {running: all.filter(row => row.state === 'running').length,
                vcpus: all.length * template.spec.vcpus, memory_mib: all.length * template.spec.memory_mib}});
    }
    if (url.pathname === `/v1/vms/${template.id}`) {
        if (state.selectedError) return response({error: 'Temporary VM observation failure'}, 503);
        return response(vm(1));
    }
    return original(input, init);
};
