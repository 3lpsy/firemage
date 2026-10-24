const keys = { Esc: '\x1b', Tab: '\t', Left: '\x1b[D', Down: '\x1b[B', Up: '\x1b[A', Right: '\x1b[C' };

export function terminalInteractionBinder() { return bindTerminalInteraction; }
export function terminalKey(id, key) {
  document.getElementById(id)?.dispatchEvent(new CustomEvent('firemage-terminal-key', { detail: key }));
}

// Fit once per animation frame; never reconnect or replace the terminal during a resize.
export function bindTerminalInteraction(terminal, container, fit, resized) {
  let frame, disposed = false, ctrl = false, alt = false, lastRows = 0, lastCols = 0;
  const schedule = () => {
    if (disposed || frame !== undefined) return;
    frame = requestAnimationFrame(() => {
      frame = undefined;
      if (disposed || container.clientWidth <= 0 || container.clientHeight <= 0) return;
      fit.fit();
      if (terminal.rows !== lastRows || terminal.cols !== lastCols) {
        lastRows = terminal.rows; lastCols = terminal.cols;
        resized();
      }
    });
  };
  const reset = () => {
    ctrl = alt = false;
    for (const button of document.querySelectorAll('[data-terminal-modifier]')) {
      if (button.dataset.terminal === container.id) button.setAttribute('aria-pressed', 'false');
    }
  };
  const key = event => {
    if (terminal.options.disableStdin) { reset(); return; }
    if (event.detail === 'Ctrl' || event.detail === 'Alt') {
      if (event.detail === 'Ctrl') ctrl = !ctrl; else alt = !alt;
      for (const button of document.querySelectorAll('[data-terminal-modifier]')) {
        if (button.dataset.terminal === container.id) {
          button.setAttribute('aria-pressed', String(button.dataset.terminalModifier === 'Ctrl' ? ctrl : alt));
        }
      }
    } else if (Object.hasOwn(keys, event.detail)) {
      let data = keys[event.detail];
      if (['Left', 'Down', 'Up', 'Right'].includes(event.detail) && (ctrl || alt)) {
        data = `\x1b[1;${1 + (alt ? 2 : 0) + (ctrl ? 4 : 0)}${data.at(-1)}`;
      } else if (alt) data = '\x1b' + data;
      reset();
      terminal.input(data, true);
    }
    terminal.focus();
  };
  const beforeInput = event => {
    if (event.isComposing || event.inputType === 'insertFromPaste') reset();
  };
  // Capture before xterm consumes these events; even a single ASCII paste stays literal.
  container.addEventListener('paste', reset, true);
  container.addEventListener('compositionstart', reset, true);
  container.addEventListener('beforeinput', beforeInput, true);
  const observer = new ResizeObserver(schedule);
  observer.observe(container);
  container.addEventListener('firemage-terminal-key', key);
  schedule();
  return {
    schedule,
    reset,
    // Only an explicitly armed modifier changes input. Paste and IME remain intact.
    input(data) {
      if (/^[\x20-\x7e]$/.test(data) && !terminal.options.disableStdin) {
        if (ctrl && /^[a-zA-Z@\[\\\]\^_]$/.test(data)) data = String.fromCharCode(data.toUpperCase().charCodeAt(0) & 31);
        if (alt) data = '\x1b' + data;
      }
      if (ctrl || alt) reset();
      return data;
    },
    dispose() {
      disposed = true;
      if (frame !== undefined) cancelAnimationFrame(frame);
      observer.disconnect();
      container.removeEventListener('firemage-terminal-key', key);
      container.removeEventListener('paste', reset, true);
      container.removeEventListener('compositionstart', reset, true);
      container.removeEventListener('beforeinput', beforeInput, true);
      reset();
    },
  };
}
