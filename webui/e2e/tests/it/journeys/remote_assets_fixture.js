// Exercise browser request bodies; runtime transport and installation have separate tests.
const original = window.fetch.bind(window), vm = arguments[0];
const fileId = '10000000-0000-4000-8000-000000000001';
const gitId = '10000000-0000-4000-8000-000000000002';
const direct = {route: {mode: 'direct'}};
const asset = (id, alias, kind) => ({id, alias, filename: kind === 'git' ? 'repository.tar' : 'config.toml',
  source_kind: kind, resolved_commit: kind === 'git' ? 'a'.repeat(40) : null,
  size_bytes: 1024, sha256: 'b'.repeat(64), created_at: 0, updated_at: 0, vm_count: 1});
const response = (value, status = 200) => new Response(JSON.stringify(value), {
  status, headers: {'Content-Type': 'application/json'},
});
const state = window.__remoteAssets = {assets: [asset(fileId, 'remote-config', 'url'), asset(gitId, 'app-repo', 'git')],
  writes: [], refreshes: [], failRefresh: false, vm, restore() { window.fetch = original; }};
state.sources = {
  [fileId]: {revision: 1, source_kind: 'url', url: 'https://example.com/config?token=REDACTED',
    sha256: null, connection: direct, effective_dns: 'server', auth: {}, git: null},
  [gitId]: {revision: 1, source_kind: 'git', url: 'ssh://git@example.com/team/app.git',
    sha256: null, connection: direct, effective_dns: 'server',
    auth: {ssh: {username: 'git', private_key_secret: 'ssh-key', passphrase_secret: null, host_key: {mode: 'tofu'}}},
    git: {reference: {kind: 'branch', name: 'main'}, submodules: false},
    observed_host_key: {host: 'example.com', port: 22, fingerprint: 'SHA256:fixture'}},
};
state.vm.spec.attachments = [fileId, gitId].map((id, index) => ({asset_id: id,
  attachment_id: `20000000-0000-4000-8000-00000000000${index + 1}`,
  destination: index ? '/opt/application' : '/etc/app/config.toml', uid: 0, gid: 0, mode: 420,
  refresh: 'cached', install: 'every_start', directory_mode: 'replace'}));
window.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === 'string' ? input : input.url, location.href);
  const method = init.method || input.method || 'GET', path = url.pathname;
  const body = async () => JSON.parse(init.body ?? await input.clone().text());
  if (path === '/v1/secrets' && method === 'GET') return response(['repo-user', 'repo-token', 'aws-id', 'aws-key', 'ssh-key'].map(name => ({name})));
  if (path === '/v1/assets/page') return response({items: state.assets, total: state.assets.length,
    resource_total: state.assets.length, page: 1, per_page: 25});
  if (path === '/v1/assets' && method === 'GET') return response(state.assets);
  if (path === '/v1/assets/git' || path === '/v1/assets/import') {
    const value = await body(); state.writes.push({path, body: value});
    const row = asset('10000000-0000-4000-8000-000000000003', value.alias, path.endsWith('/git') ? 'git' : 'url');
    state.assets.push(row); state.sources[row.id] = {...value, revision: 1, source_kind: row.source_kind, effective_dns: 'server'};
    return response(row);
  }
  const match = path.match(/^\/v1\/assets\/([^/]+)\/(source|refresh|credential-usage)$/);
  if (match) {
    const [, id, action] = match;
    if (action === 'credential-usage') return response([]);
    if (action === 'refresh') {
      state.refreshes.push(id);
      return state.failRefresh ? response({error: 'Fixture download failed; cached version retained'}, 400)
        : response(state.assets.find(row => row.id === id));
    }
    if (method === 'GET') return response(state.sources[id] ?? null);
    const value = await body(); state.writes.push({path, body: value});
    const previous = state.sources[id];
    state.sources[id] = {...previous, ...value, url: value.url ?? previous.url, revision: previous.revision + 1};
    return response(state.assets.find(row => row.id === id));
  }
  if (path === `/v1/vms/${vm.id}`) {
    if (method === 'PUT') { const value = await body(); state.writes.push({path, body: value}); state.vm.spec = value; }
    return response(state.vm);
  }
  return original(input, init);
};
