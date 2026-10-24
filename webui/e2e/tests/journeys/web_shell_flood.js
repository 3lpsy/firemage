const done = arguments[arguments.length - 1];
const fixture = window.__webShell, terminal = fixture.terminal, socket = fixture.sockets.at(-1);
// Start after the connection greeting has rendered and returned its credit.
terminal.write("", () => {
const write = terminal.write;
const paste = "p".repeat(1024 * 1024), chunk = "flow-control-test\r\n".repeat(800), tail = "browser-flood-tail\r\n";
let sent = 0, outstanding = 0, copied = 0, ended = false, sawBlockedInput = false;
const chunks = 160;
const total = chunks * chunk.length + tail.length;
const finish = result => {
  if (ended) return;
  ended = true;
  clearTimeout(deadline);
  terminal.write = write;
  fixture.holdInput = false;
  delete fixture.onInput;
  delete fixture.onOutputAck;
  for (const acknowledge of fixture.inputAcks.splice(0)) acknowledge();
  done(result);
};
const deadline = setTimeout(() => finish(`timeout: output=${sent}/${total}, pending=${outstanding}, input=${copied}`), 20000);
const complete = () => {
  if (sent !== total || outstanding || copied !== paste.length) return;
  let text = "";
  for (let row = 0; row < terminal.buffer.active.length; row++) text += terminal.buffer.active.getLine(row).translateToString(true) + "\n";
  finish(text.includes("browser-flood-tail") && sawBlockedInput && !socket.closed ? "ok" : "lost rendered output or connection");
};
// Delay completion so the receive window has time to fill even on a fast browser.
terminal.write = function(bytes, callback) { write.call(this, bytes, () => setTimeout(callback, 10)); };
fixture.holdInput = true;
fixture.onInput = data => {
  const bytes = atob(data);
  if (/[^p]/.test(bytes)) { finish("paste bytes changed"); return; }
  copied += bytes.length;
  complete();
};
const pump = () => {
  while (!ended && sent < total) {
    const bytes = sent < chunks * chunk.length ? chunk : tail;
    if (outstanding + bytes.length > 65536) break;
    outstanding += bytes.length;
    sent += bytes.length;
    socket.onmessage({data: JSON.stringify({type: "output", data: btoa(bytes)})});
  }
};
fixture.onOutputAck = bytes => {
  if (bytes <= 0 || bytes > outstanding) { finish(`invalid render acknowledgment: bytes=${bytes}, outstanding=${outstanding}, sent=${sent}, input=${copied}`); return; }
  outstanding -= bytes;
  sawBlockedInput ||= fixture.inputAcks.length > 0 && copied < paste.length;
  pump();
  if (sent === total && !outstanding) {
    fixture.holdInput = false;
    for (const acknowledge of fixture.inputAcks.splice(0)) queueMicrotask(acknowledge);
  }
  complete();
};
terminal.paste(paste);
pump();

});
