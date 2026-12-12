import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test, beforeEach } from "node:test";

const source = await readFile(new URL("../src/clipboard.js", import.meta.url), "utf8");
const { copyContent } = await import(`data:text/javascript;base64,${Buffer.from(source).toString("base64")}`);
let copied;
beforeEach(() => {
  copied = undefined;
  globalThis.location = { origin: "https://example.test" };
  globalThis.window = { dispatchEvent() {} };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: {
    writeText: async value => { copied = value; },
    write: async items => { copied = await items[0].content["text/plain"].then(blob => blob.text()); },
  } } });
  globalThis.ClipboardItem = class { constructor(content) { this.content = content; } };
});
const file = "/v1/vms/test/files/download?inode=31";

test("copies literal configuration without altering whitespace or markup", async () => {
  const text = 'userdata = "<script>\\n"\n  spaces  \n';
  assert.equal(await copyContent("text", text), "");
  assert.equal(copied, text);
});

test("copies UTF-8 split across response chunks as plain text", async () => {
  const bytes = new TextEncoder().encode("résumé\n");
  globalThis.fetch = async (url, options) => {
    assert.equal(url, `https://example.test${file}`);
    assert.equal(options.credentials, "same-origin");
    return new Response(new ReadableStream({ start(controller) {
      controller.enqueue(bytes.slice(0, 2)); controller.enqueue(bytes.slice(2)); controller.close();
    } }));
  };
  assert.equal(await copyContent("file", file), "");
  assert.equal(copied, "résumé\n");
});

test("rejects cross-origin and non-file locations", async () => {
  globalThis.fetch = async () => assert.fail("unexpected request");
  for (const path of ["https://other.test" + file, "/v1/secrets/key"]) {
    assert.equal(await copyContent("file", path), "Invalid file location");
    assert.equal(copied, undefined);
  }
});

test("HTTP errors and binary files do not overwrite clipboard", async () => {
  for (const response of [new Response("denied", { status: 403 }), new Response(new Uint8Array([255])), new Response("nul\0byte")]) {
    globalThis.fetch = async () => response;
    assert.notEqual(await copyContent("file", file), "");
    assert.equal(copied, undefined);
  }
});

test("oversized text cancels the response stream", async () => {
  let cancelled = false;
  globalThis.fetch = async () => new Response(new ReadableStream({
    start(controller) { controller.enqueue(new Uint8Array(1024 * 1024 + 1)); },
    cancel() { cancelled = true; },
  }));
  assert.equal(await copyContent("file", file), "Copy supports text files up to 1 MiB");
  assert.equal(cancelled, true);
  assert.equal(copied, undefined);
});

test("clipboard denial is reported and never claimed as success", async () => {
  for (const [rejection, expected] of [[new Error("Permission denied"), "Permission denied"], [undefined, "Copy failed"]]) {
    navigator.clipboard.writeText = async () => { throw rejection; };
    assert.equal(await copyContent("text", "value"), expected);
    assert.equal(copied, undefined);
  }
});

test("starts file clipboard write before file loading resolves", async () => {
  let begin;
  let wrote = false;
  globalThis.fetch = () => new Promise(resolve => { begin = resolve; });
  const write = navigator.clipboard.write;
  navigator.clipboard.write = items => { wrote = true; return write(items); };
  const result = copyContent("file", file);
  assert.equal(wrote, true);
  begin(new Response("loaded"));
  assert.equal(await result, "");
  assert.equal(copied, "loaded");
});

const { terminalText, bindTerminalCopy, observeTerminalCopy } = await import(`data:text/javascript;base64,${Buffer.from(source).toString("base64")}`);

function terminalFixture(selection = "") {
  const rows = [
    { text: "long  ", wrapped: false },
    { text: "line", wrapped: true },
    { text: "next", wrapped: false },
    { text: "", wrapped: false },
  ];
  return {
    selection, listeners: {},
    getSelection() { return this.selection; },
    buffer: { active: { length: rows.length, getLine(index) {
      const row = rows[index];
      return row && { isWrapped: row.wrapped, translateToString(trim) {
        return trim ? row.text.trimEnd() : row.text;
      } };
    } } },
    onSelectionChange(callback) { this.listeners.selection = callback; return { dispose() {} }; },
    onWriteParsed(callback) { this.listeners.parsed = callback; return { dispose() {} }; },
    attachCustomKeyEventHandler(callback) { this.key = callback; },
    clearSelection() { this.selection = ""; this.listeners.selection?.(); },
  };
}

test("terminal selection is exact, including whitespace; fallback joins wrapped rows", () => {
  for (const selection of ["selected\ntext  ", "   "]) {
    assert.equal(terminalText(terminalFixture(selection)), selection);
  }
  assert.equal(terminalText(terminalFixture()), "long  line\nnext");
});

test("Ctrl+C copies a selection and interrupts only without one", async () => {
  globalThis.CustomEvent = class extends Event { constructor(type, { detail }) { super(type); this.detail = detail; } };
  const container = new EventTarget();
  container.id = "shell";
  globalThis.document = new EventTarget();
  document.getElementById = id => id === container.id ? container : null;
  const terminal = terminalFixture("partial output");
  const events = [];
  const stop = observeTerminalCopy("shell", (kind, value) => events.push([kind, value]));
  const binding = bindTerminalCopy(terminal, container);
  const press = (type, more = {}) => {
    const event = { type, ctrlKey: true, key: "c", preventDefault() { this.prevented = true; }, ...more };
    return [terminal.key(event), event.prevented === true];
  };
  assert.deepEqual(press("keydown"), [false, true]);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(copied, "partial output");
  assert.deepEqual(events.at(-1), ["feedback", "Copied"]);
  // The selection is gone, yet this press's repeat and keyup still stay out of the guest.
  assert.equal(terminal.selection, "");
  assert.deepEqual(press("keydown", { repeat: true }), [false, true]);
  assert.deepEqual(press("keyup"), [false, true]);
  copied = undefined;
  assert.deepEqual(press("keydown"), [true, false]);
  assert.deepEqual(press("keyup"), [true, false]);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(copied, undefined);
  // A refused clipboard keeps the selection for the Copy control.
  terminal.selection = "kept";
  navigator.clipboard.writeText = async () => { throw new Error("Permission denied"); };
  assert.deepEqual(press("keydown"), [false, true]);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(terminal.selection, "kept");
  assert.deepEqual(events.at(-1), ["feedback", "Permission denied"]);
  // Ctrl+Shift+C copies and leaves the selection in place.
  navigator.clipboard.writeText = async value => { copied = value; };
  assert.deepEqual(press("keydown", { shiftKey: true, key: "C" }), [false, true]);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(copied, "kept");
  assert.equal(terminal.selection, "kept");
  binding.dispose();
  stop();
});

test("terminal binding updates labels, reports keyboard denial and disposes listeners", async () => {
  globalThis.CustomEvent = class extends Event { constructor(type, { detail }) { super(type); this.detail = detail; } };
  const container = new EventTarget();
  container.id = "shell";
  globalThis.document = new EventTarget();
  document.getElementById = id => id === container.id ? container : null;
  const terminal = terminalFixture();
  const events = [];
  const stop = observeTerminalCopy("shell", (kind, value) => events.push([kind, value]));
  const binding = bindTerminalCopy(terminal, container);
  assert.deepEqual(events.at(-1), ["label", "Copy output"]);
  terminal.selection = "  ";
  terminal.listeners.selection();
  assert.deepEqual(events.at(-1), ["label", "Copy selection"]);
  navigator.clipboard.writeText = async () => { throw new Error("Permission denied"); };
  const key = { type: "keydown", ctrlKey: true, shiftKey: true, key: "C", preventDefault() { this.prevented = true; } };
  assert.equal(terminal.key(key), false);
  assert.equal(key.prevented, true);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(events.at(-1), ["feedback", "Permission denied"]);
  assert.equal(terminal.key({ ...key, altKey: true }), true);
  assert.equal(terminal.key({ ...key, metaKey: true }), true);
  terminal.selection = "";
  assert.equal(terminal.key(key), true);
  binding.dispose();
  assert.equal(await copyContent("terminal", "shell"), "TTY stream is not ready");
  const count = events.length;
  terminal.listeners.selection();
  assert.equal(events.length, count);
  stop();
});
