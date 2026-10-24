Bounded usbmuxd v1 protocol parsing for device-authorized hardware workers.

- Rejects unknown operations, host pairing mutations and duplicate plist keys.
- Reconstructs requests from typed fields; never forwards a guest request blob.
- Fixed frame, nesting, collection, handshake and write limits.
- Host broker supplies filtered devices and authorized streams; no host socket access here.
