Validated hardware identities, grants, client endpoints and monitoring wire types.

- WASM-safe; no host sockets, paths or process authority.
- Raw USB, usbmuxd and Bluetooth access methods have distinct identities and authority. `HardwareMethod` is the single discriminator for capabilities, events and endpoints.
- `HardwareInventory::for_method` splits inventory by access method for per-method views.
- Legacy USB service names, including the `usb` endpoint key, deserialize as hidden aliases; output uses `usbmuxd`.
- Owner updates may withdraw or narrow existing grants.
- `HardwareCapability.host` (socket, peer uid, adapters and their configured or discovered source) is filled for administrators only.
- Service endpoints are keyed by method and survive inactive grants; raw USB has no network endpoint or environment entry. `granted_environment` gives the guest variables, unsetting reserved methods without a grant.
