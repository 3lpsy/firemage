import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

const source = (await readFile(new URL("../src/shell.js", import.meta.url), "utf8"))
  .replace(/^import .*;$/gm, "");
const { createInputQueue } = await import(`data:text/javascript;base64,${Buffer.from(source).toString("base64")}`);

function socket() {
  return {
    bufferedAmount: 0,
    received: [],
    send(text) {
      const frame = JSON.parse(text);
      assert.equal(frame.type, "input");
      const bytes = Buffer.from(frame.data, "base64");
      assert.ok(bytes.length <= 4096);
      this.received.push(bytes);
      this.bufferedAmount += Buffer.byteLength(text);
    },
  };
}

test("a large UTF-8 paste waits for the socket and preserves following keystrokes", context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const connection = socket();
  const input = createInputQueue(connection, error => assert.fail(error.message));
  const paste = new TextEncoder().encode("résumé\n".repeat(150000));
  input.push(paste);
  input.push(new TextEncoder().encode("next\n"));
  assert.ok(connection.bufferedAmount < 72000);
  assert.ok(Buffer.concat(connection.received).length < paste.length);
  for (let tick = 0; tick < 500; tick++) {
    connection.bufferedAmount = Math.max(0, connection.bufferedAmount - 16384);
    context.mock.timers.tick(16);
    assert.ok(connection.bufferedAmount < 72000);
  }
  assert.deepEqual(Buffer.concat(connection.received), Buffer.concat([paste, Buffer.from("next\n")]));
  input.dispose();
});

test("disconnect discards pending paste and cancels the drain", context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const connection = socket();
  connection.bufferedAmount = 65536;
  const input = createInputQueue(connection, error => assert.fail(error.message));
  input.push(new Uint8Array(1024 * 1024));
  input.dispose();
  connection.bufferedAmount = 0;
  context.mock.timers.tick(1000);
  input.push(new Uint8Array([1]));
  assert.equal(connection.received.length, 0);
});

test("input over the 4 MiB queue is refused without failing the connection", context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const connection = socket();
  connection.bufferedAmount = 65536;
  const input = createInputQueue(connection, error => assert.fail(error.message));
  assert.equal(input.push(new Uint8Array(5 * 1024 * 1024)), false);
  assert.equal(input.push(new Uint8Array(4 * 1024 * 1024)), true);
  assert.equal(input.push(new Uint8Array([1])), false);
  for (let tick = 0; tick < 500; tick++) {
    connection.bufferedAmount = 0;
    context.mock.timers.tick(16);
  }
  assert.equal(Buffer.concat(connection.received).length, 4 * 1024 * 1024);
  assert.equal(input.push(new Uint8Array([1])), true);
  input.dispose();
});

test("guest input credit limits sends while the socket itself is writable", context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const connection = socket();
  const input = createInputQueue(connection, error => assert.fail(error.message), 0);
  input.push(new Uint8Array(1024 * 1024));
  assert.equal(connection.received.length, 0);
  input.grant(8);
  assert.equal(connection.received.length, 8);
  connection.bufferedAmount = 0;
  context.mock.timers.tick(1000);
  assert.equal(connection.received.length, 8);
  input.grant(1);
  assert.equal(connection.received.length, 9);
  input.dispose();
});

test("resize is coalesced while input credits are exhausted", () => {
  const frames = [];
  const connection = { bufferedAmount: 0, send: text => frames.push(JSON.parse(text)) };
  const input = createInputQueue(connection, error => assert.fail(error.message), 0);
  input.resize(24, 80);
  input.resize(40, 120);
  input.push(new Uint8Array([65]));
  input.grant(1);
  assert.deepEqual(frames, [{ type: "resize", rows: 40, cols: 120 }]);
  input.grant(1);
  assert.equal(frames[1].data, "QQ==");
  input.dispose();
});

test("invalid input credits fail without releasing queued input", () => {
  for (const frames of [0, -1, 1.5, 9, "1"]) {
    const connection = socket();
    const errors = [];
    const input = createInputQueue(connection, error => errors.push(error.message), 0);
    input.push(new Uint8Array([65]));
    input.grant(frames);
    assert.deepEqual(errors, ["Invalid shell input acknowledgment"]);
    assert.equal(connection.received.length, 0);
  }
});

test("detach drops unsent input and waits for a credit like any frame", () => {
  const frames = [];
  const connection = { bufferedAmount: 0, send: text => frames.push(JSON.parse(text)) };
  const input = createInputQueue(connection, error => assert.fail(error.message), 0);
  input.push(new Uint8Array(8192));
  input.detach();
  assert.equal(frames.length, 0);
  input.grant(2);
  assert.deepEqual(frames, [{ type: "detach" }]);
  input.dispose();
});
