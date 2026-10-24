import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
const source = await readFile(new URL('../src/terminal_interaction.js', import.meta.url), 'utf8');
const { bindTerminalInteraction } = await import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`);
function fixture() {
  let observer, callback, fits = 0, sizes = 0, canceled = 0;
  globalThis.document = { querySelectorAll: () => [] };
  globalThis.ResizeObserver = class { constructor(cb) { observer = cb; } observe() {} disconnect() {} };
  globalThis.requestAnimationFrame = cb => { callback = cb; return 1; };
  globalThis.cancelAnimationFrame = () => { canceled++; callback = undefined; };
  const container = new EventTarget();
  Object.assign(container, { id: 'terminal', clientWidth: 300, clientHeight: 200 });
  const terminal = { rows: 10, cols: 30, options: { disableStdin: false }, focus() {}, input() {} };
  const binding = bindTerminalInteraction(terminal, container, { fit() { fits++; } }, () => { sizes++; });
  const flush = () => { const cb = callback; callback = undefined; cb?.(); };
  const key = value => { const event = new Event('firemage-terminal-key'); event.detail = value; container.dispatchEvent(event); };
  return { binding, terminal, container, key, flush, resize: () => observer(), stats: () => ({ fits, sizes, canceled }) };
}
test('resize bursts fit once and only changed dimensions notify the PTY', () => {
  const f = fixture();
  f.resize(); f.resize(); f.flush();
  assert.deepEqual(f.stats(), { fits: 1, sizes: 1, canceled: 0 });
  f.resize(); f.flush();
  assert.equal(f.stats().sizes, 1);
  f.terminal.cols = 40; f.resize(); f.flush();
  assert.equal(f.stats().sizes, 2);
  f.resize(); f.binding.dispose(); f.flush();
  assert.deepEqual(f.stats(), { fits: 3, sizes: 2, canceled: 1 });
});
test('touch modifiers affect one input and preserve pasted and composed text', () => {
  const f = fixture(); f.flush();
  f.key('Ctrl'); assert.equal(f.binding.input('c'), '\x03');
  assert.equal(f.binding.input('c'), 'c');
  f.key('Alt'); assert.equal(f.binding.input('x'), '\x1bx');
  f.key('Ctrl'); assert.equal(f.binding.input('pasted text'), 'pasted text');
  f.key('Ctrl'); assert.equal(f.binding.input('界'), '界');
  f.key('Alt'); assert.equal(f.binding.input('界'), '界');
  f.key('Ctrl'); f.binding.reset(); assert.equal(f.binding.input('c'), 'c');
  f.terminal.options.disableStdin = true; f.key('Ctrl');
  f.terminal.options.disableStdin = false; assert.equal(f.binding.input('c'), 'c');
  f.binding.dispose();
});

test('single-character paste and composition clear armed modifiers before terminal input', () => {
  const f = fixture(); f.flush();
  f.key('Ctrl'); f.container.dispatchEvent(new Event('paste'));
  assert.equal(f.binding.input('c'), 'c');
  f.key('Alt'); f.container.dispatchEvent(new Event('compositionstart'));
  assert.equal(f.binding.input('a'), 'a');
  let sent; f.terminal.input = data => { sent = data; };
  f.key('Ctrl'); f.key('Left'); assert.equal(sent, '\x1b[1;5D');
  f.key('Alt'); f.key('Right'); assert.equal(sent, '\x1b[1;3C');
  f.binding.dispose();
});
