const original = window.fetch.bind(window);
const key = '11111111-1111-4111-8111-111111111111';
const first = '22222222-2222-4222-8222-222222222222';
const second = '33333333-3333-4333-8333-333333333333';
const identity = {
  id: key, owner_id: key, alias: 'managed-signing', description: 'Browser fixture', purpose: 'git_signing',
  enabled: true, generation: 1, status: 'ready', status_detail: null, vm_count: 0, last_used_at: null, reused_by: [],
  active: {revision: 1, format_version: 1, algorithm: 'ed25519', fingerprint: 'SHA256:fixture', public_key_digest: 'SHA256:fixture',
    unlock_mode: 'managed', created_at: 0, certificate: null, public_material: []}
};
const trust = {
  id: '44444444-4444-4444-8444-444444444444', owner_id: key, alias: 'forge-trust', description: '', generation: 1,
  configuration: {kind: 'ssh', host: 'git.example.com', port: 22, mode: 'preapproved', connection: {route: {mode: 'direct'}}},
  public_material: [], fingerprints: ['SHA256:fixture'], status: 'ready', status_detail: null,
  enrolled_at: 0, last_observed_at: null, observed_fingerprint: null, binding_count: 0
};
const page = items => ({items, total: items.length, resource_total: items.length, page: 1, per_page: 25, pages: 1});
const response = value => new Response(JSON.stringify(value), {status: 200, headers: {'content-type': 'application/json'}});
const state = window.__credentialFixture = {original, key, first, second, identity, usage: [], requests: [], pending: [], details: [], writes: [], edits: []};
window.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === 'string' ? input : input.url, location.href);
  const method = init.method || input.method || 'GET';
  state.requests.push({path: url.pathname, method});
  if (url.pathname === '/v1/server-trust/page') return response(page([trust]));
  if (url.pathname === `/v1/server-trust/${trust.id}`) return response(trust);
  if (url.pathname === '/v1/identity-events/page') return response(page([1, 2].map(index => ({
    id: `event-${index}`, occurred_at: 1791590400, identity_id: key, identity_alias: identity.alias,
    vm_id: first, run_id: null, actor_id: null, purpose: 'ssh_auth', generation: 1,
    action: 'SSH authentication', outcome: 'allowed', reason: 'SSH authentication allowed',
    message: 'Authentication succeeded', fingerprint: 'SHA256:fixture', remote_user: 'git',
    host_fingerprint: 'SHA256:host', require_host_bound: false, destination_verified: false,
    duration_ms: 18, repeated: 1
  }))));
  if (url.pathname === '/v1/identities/page') return response(page([identity]));
  if (url.pathname === `/v1/identities/${key}/rotate` && method === 'POST') {
    state.rotation = JSON.parse(init.body ?? await input.clone().text());
    return response(identity);
  }
  if (url.pathname === `/v1/identities/${key}`) {
    if (method === 'PATCH') {
      const body = JSON.parse(init.body ?? await input.clone().text());
      state.edits.push(body);
      if (body.generation !== identity.generation) return new Response(JSON.stringify({error:'Credential changed; reload before editing.'}), {status:409, headers:{'content-type':'application/json'}});
      return response(identity);
    }
    if (state.holdDetails) return new Promise(resolve => state.details.push(() => resolve(response(identity))));
    return response(identity);
  }
  if (url.pathname === `/v1/identities/${key}/usage`) return response(state.usage);
  if (url.pathname === '/v1/vms/page') return response(page([{id:first, name:'first-vm'}, {id:second,name:'second-vm'}]));
  if (url.pathname === `/v1/vms/${first}/identities` || url.pathname === `/v1/vms/${second}/identities`) {
    if (method === 'PUT') {
      state.writes.push({path: url.pathname, body: JSON.parse(init.body ?? await input.clone().text())});
      return response({revision: 10, bindings: []});
    }
    return new Promise(resolve => state.pending.push({path:url.pathname, release: value => resolve(response(value))}));
  }
  return original(input, init);
};
