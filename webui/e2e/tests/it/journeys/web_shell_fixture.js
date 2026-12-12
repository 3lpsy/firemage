const id = arguments[0];
const original = window.fetch;
const OriginalSocket = window.WebSocket;
const OriginalTerminal = window.Terminal;
const fixture = window.__webShell = { original, OriginalSocket, OriginalTerminal, sockets: [], fail: true, sent: [], inputAcks: [] };
window.Terminal = class extends OriginalTerminal {
  constructor(options) { super(options); fixture.terminal = this; }
};
window.fetch = async function(input, init) {
  const url = new URL(typeof input === 'string' ? input : input.url, location.origin);
  const method = init?.method || (typeof input === 'string' ? 'GET' : input.method);
  if (url.pathname === `/v1/vms/${id}/shell/sessions` && method === 'GET') {
    const respond = () => new Response(JSON.stringify(fixture.sessions || []), {headers: {'Content-Type': 'application/json'}});
    if (fixture.deferListing) {
      fixture.deferListing = false;
      return new Promise(resolve => { fixture.resolveListing = () => resolve(respond()); });
    }
    return respond();
  }
  // Added sessions live in memory here, like the guest list; POST and DELETE need session and CSRF.
  if (url.pathname === `/v1/vms/${id}/shell/added-sessions` && method === 'GET') {
    return new Response(JSON.stringify(fixture.added || []), {headers: {'Content-Type': 'application/json'}});
  }
  if (url.pathname.startsWith(`/v1/vms/${id}/shell/added-sessions`)) {
    // The app's API client passes a Request, not an init dictionary.
    if (input?.credentials !== 'same-origin' || !input.headers?.get('X-CSRF-Token')) throw Error('added sessions require session and CSRF');
    if (method === 'POST') {
      const body = await input.json();
      fixture.addBodies = [...(fixture.addBodies || []), body];
      fixture.added = [...(fixture.added || []), body];
      return new Response(JSON.stringify(body), {status: 201, headers: {'Content-Type': 'application/json'}});
    }
    const name = url.pathname.split('/').at(-1);
    fixture.deleted = [...(fixture.deleted || []), name];
    fixture.added = (fixture.added || []).filter(session => session.name !== name);
    fixture.sessions = (fixture.sessions || []).filter(session => session.name !== name);
    const socket = fixture.sockets.at(-1);
    if (!socket?.closed) queueMicrotask(() => socket?.onmessage?.({data: JSON.stringify({type: 'exit', code: null, signal: 9})}));
    return new Response(null, {status: 204});
  }
  if (url.pathname.startsWith(`/v1/vms/${id}/shell/sessions/`) && method === 'DELETE') {
    const name = url.pathname.split('/').at(-1);
    fixture.killed = [...(fixture.killed || []), name];
    fixture.sessions = (fixture.sessions || []).filter(session => session.name !== name);
    // The guest hangs up the killed session's attached client.
    const socket = fixture.sockets.at(-1);
    if (!socket?.closed) queueMicrotask(() => socket?.onmessage?.({data: JSON.stringify({type: 'exit', code: null, signal: 1})}));
    return new Response(null, {status: 204});
  }
  if (url.pathname === `/v1/vms/${id}/shell/sessions`) {
    fixture.posts = (fixture.posts || 0) + 1;
    if (init?.credentials !== 'same-origin' || !init?.headers?.['X-CSRF-Token']) throw Error('shell ticket requires session and CSRF');
    const body = JSON.parse(init.body);
    fixture.bodies = [...(fixture.bodies || []), body];
    // Attaching creates a named session the guest then lists.
    if (body.session && !(fixture.sessions || []).some(session => session.name === body.session)) {
      fixture.sessions = [...(fixture.sessions || []), {name: body.session, state: 'running', attached: true, rows: 24, cols: 80, started: 1, program: '/bin/sh'}];
    }
    const respond = () => new Response(JSON.stringify({url: `/v1/vms/${id}/shell/ws`, ticket: 'fm_shell_fixture'}), {headers: {'Content-Type': 'application/json'}});
    if (fixture.deferNext) {
      fixture.deferNext = false;
      fixture.pendingSignal = init.signal;
      return new Promise(resolve => { fixture.resolvePending = () => resolve(respond()); });
    }
    return respond();
  }
  const response = await original.call(window, input, init);
  if (url.pathname === `/v1/vms/${id}` && (init?.method || 'GET') === 'GET' && response.ok) {
    const value = await response.json();
    value.state = 'running';
    if (fixture.webTerminal) value.spec.web_terminal = fixture.webTerminal;
    if (fixture.workload) value.spec.workload = fixture.workload;
    return new Response(JSON.stringify(value), {headers: {'Content-Type': 'application/json'}});
  }
  return response;
};
window.WebSocket = class {
  bufferedAmount = 0;
  constructor(url, protocols) {
    const address = new URL(url);
    if (address.pathname !== `/v1/vms/${id}/shell/ws` || address.search || protocols?.[0] !== 'firemage-shell-v2' || protocols?.[1] !== 'fm_shell_fixture') throw Error('unexpected shell socket ticket transport');
    fixture.sockets.push(this);
    // Like the server, a named session or `main` answers `attached` and a plain shell `ready`.
    const body = fixture.bodies?.at(-1) || {};
    const session = body.main ? 'main' : body.session;
    const readiness = fixture.readiness || (session ? {type: 'attached', session, created: false} : {type: 'ready'});
    setTimeout(() => {
      if (this.closed) return;
      if (fixture.fail) { fixture.fail = false; this.onerror?.({}); }
      else {
        this.onmessage?.({data: JSON.stringify({type: 'flow-control', input_frames: 8, output_bytes: 65536})});
        this.onmessage?.({data: JSON.stringify(readiness)});
        this.onmessage?.({data: JSON.stringify({type: 'output', data: btoa('\x1b[31mguest-shell-ready\x1b[0m\r\n$ ')})});
      }
    }, 20);
  }
  send(text) {
    const frame = JSON.parse(text);
    fixture.sent.push(frame);
    if (frame.type === 'output-ack') fixture.onOutputAck?.(frame.bytes);
    if (frame.type === 'input') fixture.onInput?.(frame.data);
    if (frame.type === 'detach') queueMicrotask(() => this.onmessage?.({data: JSON.stringify({type: 'detached', reason: 'requested'})}));
    if (frame.type === 'input' || frame.type === 'resize') {
      const acknowledge = () => this.onmessage?.({data: JSON.stringify({type: 'input-ack', frames: 1})});
      if (fixture.holdInput) fixture.inputAcks.push(acknowledge);
      else queueMicrotask(acknowledge);
    }
  }
  close() { this.closed = true; }
};
