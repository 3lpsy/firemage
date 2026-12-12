import "/assets/vendor/xterm.js";
import "/assets/vendor/addon-fit.js";

// Owns the terminal and one connection at a time; the caller owns status and controls and
// hears `connecting`, `connected`, `disconnected`, `failed`, `exited` and `detached`, plus
// `refused` for input it dropped while the connection stays open.
export function mountShell(containerId, id, csrf, onState, bindCopy, bindInteraction) {
  const container = document.getElementById(containerId);
  const terminal = new globalThis.Terminal({
    cursorBlink: true, disableStdin: true, scrollback: 3000, macOptionClickForcesSelection: true,
    fontSize: 13, fontFamily: "ui-monospace, monospace",
    theme: { background: "#000000", foreground: "#ffffff" },
  });
  const fit = new globalThis.FitAddon.FitAddon();
  terminal.loadAddon(fit);
  terminal.open(container);
  const copy = bindCopy(terminal, container);
  let disposed = false;
  let session;
  const encoder = new TextEncoder();
  const isCurrent = current => !disposed && session === current && !current.controller.signal.aborted;
  const report = (state, detail = "") => { if (!disposed) onState(state, String(detail)); };
  const disconnect = () => {
    const current = session;
    session = undefined;
    if (current) {
      current.controller.abort();
      clearTimeout(current.timer);
      current.input?.dispose();
      if (current.socket) {
        current.socket.onmessage = current.socket.onerror = current.socket.onclose = null;
        current.socket.close();
      }
    }
    terminal.options.disableStdin = true;
    interaction.reset();
  };
  const fail = (current, error) => {
    if (!isCurrent(current)) return;
    disconnect();
    report("failed", error.message);
  };
  const send = message => {
    const current = session;
    if (!current || !current.ready || !isCurrent(current)) return;
    try { current.socket.send(JSON.stringify(message)); }
    catch (error) { fail(current, error); }
  };
  const sendSize = () => {
    if (session?.ready) session.input.resize(Math.max(1, Math.min(terminal.rows, 500)), Math.max(1, Math.min(terminal.cols, 500)));
  };
  const interaction = bindInteraction(terminal, container, fit, sendSize);
  document.fonts.load('13px "Firemage Mono"').then(() => {
    if (!disposed) { terminal.options.fontFamily = '"Firemage Mono", monospace'; interaction.schedule(); }
  }).catch(() => {});
  let refused = false;
  const input = terminal.onData(data => {
    if (terminal.options.disableStdin) return;
    const accepted = session?.input?.push(encoder.encode(interaction.input(data)));
    // The next accepted input reports an empty detail, which clears the notice.
    if (accepted === false || refused) {
      refused = accepted === false;
      report("refused", refused ? "Paste not sent: it would exceed the 4 MiB input queue" : "");
    }
  });
  // `body` is the ticket request; `reset` clears output a reattach would replay.
  const connect = async (body, reset) => {
    disconnect();
    if (disposed) return;
    if (reset) { terminal.reset(); copy.refresh(); }
    const current = { controller: new AbortController(), queued: 0, ready: false };
    session = current;
    report("connecting");
    current.timer = setTimeout(() => fail(current, new Error("Guest helper did not respond. Check the guest kernel and initialization.")), 15000);
    try {
      const response = await fetch(`/v1/vms/${encodeURIComponent(id)}/shell/sessions`, {
        method: "POST", credentials: "same-origin", signal: current.controller.signal,
        headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf }, body,
      });
      if (!isCurrent(current)) return;
      if (response.status === 401) window.dispatchEvent(new Event("firemage-session-expired"));
      const value = await response.json();
      if (!response.ok) throw new Error(value.error || `Request failed (${response.status})`);
      if (!isCurrent(current)) return;
      if (typeof value.url !== "string" || !value.url.startsWith("/v1/")) throw new Error("Invalid shell connection URL");
      const url = new URL(value.url, location.href);
      if (url.origin !== location.origin || url.pathname !== `/v1/vms/${encodeURIComponent(id)}/shell/ws` || url.search || url.hash) throw new Error("Invalid shell connection URL");
      url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
      if (typeof value.ticket !== "string" || !/^fm_shell_[A-Za-z0-9_-]+$/.test(value.ticket)) throw new Error("Invalid shell ticket");
      const socket = new WebSocket(url, ["firemage-shell-v2", value.ticket]);
      current.socket = socket;
      current.input = createInputQueue(socket, error => fail(current, error), 0);
      socket.onerror = () => fail(current, new Error("Unable to connect to the guest shell"));
      socket.onclose = () => {
        if (isCurrent(current)) { disconnect(); report("disconnected"); }
      };
      socket.onmessage = event => {
        if (!isCurrent(current)) return;
        try {
          if (typeof event.data !== "string" || event.data.length > 65536) throw new Error("Invalid shell frame");
          const message = JSON.parse(event.data);
          switch (message.type) {
            case "flow-control":
              if (current.flow || message.input_frames !== 8 || message.output_bytes !== 65536) throw new Error("Invalid shell flow control");
              current.flow = true;
              current.input.grant(message.input_frames);
              break;
            case "input-ack":
              if (!current.flow) throw new Error("Unexpected shell input acknowledgment");
              current.input.grant(message.frames);
              break;
            case "ready":
            case "attached":
              if (!current.flow) throw new Error("Missing shell flow control");
              current.ready = true;
              clearTimeout(current.timer);
              terminal.options.disableStdin = false;
              report("connected");
              sendSize(); terminal.focus();
              break;
            case "output": {
              const bytes = Uint8Array.from(atob(message.data), character => character.charCodeAt(0));
              current.queued += bytes.length;
              if (current.queued > 65536) throw new Error("Shell output window exceeded");
              terminal.write(bytes, () => {
                current.queued -= bytes.length;
                if (bytes.length && isCurrent(current)) send({ type: "output-ack", bytes: bytes.length });
              });
              break;
            }
            case "exit":
              disconnect();
              report("exited", message.code ?? "");
              break;
            case "detached":
              disconnect();
              report("detached", message.reason);
              break;
            case "error": throw new Error(message.message);
            default: throw new Error("Unknown shell frame");
          }
        } catch (error) { fail(current, error); }
      };
    } catch (error) { fail(current, error); }
  };
  // A named session or `main` answers `detached`; before readiness this just closes.
  const detach = () => {
    if (session?.ready) session.input.detach();
    else { disconnect(); report("disconnected"); }
  };
  return {
    connect,
    detach,
    disconnect() { if (session) { disconnect(); report("disconnected"); } },
    clear() { terminal.reset(); copy.refresh(); },
    dispose() {
      disposed = true;
      disconnect();
      copy.dispose();
      interaction.dispose(); input.dispose(); terminal.dispose();
    },
  };
}
export function connectShell(handle, body, reset) { handle.connect(body, reset); }
export function detachShell(handle) { handle.detach(); }
export function disconnectShell(handle) { handle.disconnect(); }
export function clearShell(handle) { handle.clear(); }
export function disposeShell(handle) { handle.dispose(); }

// Pace pastes against the socket instead of disconnecting when a single onData fills it.
// The bounded queue belongs to this connection, so reconnecting never sends old input.
// `push` refuses input that would overflow it and returns false; the connection stays up.
export function createInputQueue(socket, fail, credits = Infinity) {
  const chunks = [];
  let queued = 0, offset = 0, timer, size, control, disposed = false;
  const dispose = () => {
    disposed = true;
    clearTimeout(timer);
    chunks.length = queued = offset = 0;
    size = control = undefined;
  };
  const reject = error => { dispose(); fail(error); };
  const flush = () => {
    timer = undefined;
    if (disposed) return;
    try {
      while ((control || chunks.length || size) && credits > 0 && socket.bufferedAmount < 65536) {
        if (control) { socket.send(JSON.stringify(control)); control = undefined; }
        else if (size) { socket.send(JSON.stringify(size)); size = undefined; }
        else {
          const bytes = chunks[0].subarray(offset, offset + 4096);
          socket.send(JSON.stringify({ type: "input", data: btoa(String.fromCharCode(...bytes)) }));
          queued -= bytes.length;
          offset += bytes.length;
          if (offset === chunks[0].length) { chunks.shift(); offset = 0; }
        }
        credits--;
      }
    } catch (error) { reject(error); return; }
    if ((control || chunks.length || size) && credits > 0) timer = setTimeout(flush, 16);
  };
  return {
    push(bytes) {
      if (disposed || !bytes.length) return true;
      if (bytes.length > 4 * 1024 * 1024 - queued) return false;
      chunks.push(bytes);
      queued += bytes.length;
      if (timer === undefined) flush();
      return true;
    },
    resize(rows, cols) {
      if (disposed) return;
      size = { type: "resize", rows, cols };
      if (timer === undefined) flush();
    },
    // Detaching drops input not yet sent, like the CLI's detach keys.
    detach() {
      if (disposed) return;
      chunks.length = queued = offset = 0;
      control = { type: "detach" };
      if (timer === undefined) flush();
    },
    grant(frames) {
      if (disposed) return;
      if (!Number.isInteger(frames) || frames <= 0 || credits + frames > 8) {
        reject(new Error("Invalid shell input acknowledgment"));
        return;
      }
      credits += frames;
      if (timer === undefined) flush();
    },
    dispose,
  };
}
