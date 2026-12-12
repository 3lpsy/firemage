# firemage-runtime-hardware

The runtime half of host hardware brokering: the inventory, discovery, per-VM grants and the
usbmuxd, Bluetooth and raw USB sessions that give a VM a host device.

- `HardwareBroker` is a borrowed view over a `HardwareHost` (the runtime) and the `Hardware` state
  the runtime owns. `Runtime::hardware()` hands one out; the server, CLI and engine reach the
  hardware API through it.
- `HardwareHost` is `Core + Vms + Networks + Egress + Guests` from `firemage-runtime-host`,
  blanket implemented for every `Clone` host. The reconcile loop, grant updates and guest
  environment pushes run detached with an owned host and a clone of the shared state.
- `HardwareActor` is the authority every call takes. It is derived by the host, bound to one
  engine's `Hardware` instance and rechecked against the user's disabled and admin state; the
  engine's local actor also needs its exclusively locked data directory.
- Grant updates take the `egress-catalog`, `hardware-catalog` and VM locks in that order, and
  refuse a VM with an incomplete live update.
- Broker ports go through the runtime's egress manager; a failed port update fences the VM's
  network and marks its egress for recovery.

Tests run against `firemage-runtime-test-support`'s `TestHost`. Tests that need VM definitions,
networks, egress policies or the runtime's recovery stay in the runtime; the `broker-fixture`
feature gives them read-only checks of the shared state.

A resource owner can retain its authenticated hardware actor and data-directory lock for later credential checks. `OwnerAuthority` verifies that the direct owner remains inert each time it is used.
