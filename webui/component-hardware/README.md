# component-hardware

Shared hardware access forms, VM status, and operation metadata.

- `GrantEditor` uses typed hardware requests and saves a complete revisioned grant document. Administrators add authority; owners can withdraw or narrow it.
- Raw USB grants use the VM's guest capability and need no network. usbmuxd grants disclose pairing credential access; temporary grants state their expiration conditions.
- Forms distinguish live attachment from next-start kernel requirements. usbmuxd and Bluetooth require a managed network and use the guest's normal kernel.
- `VmHardwareView` supports live recording and revocation, displays reserved client endpoints, and keeps older run views read-only.
- `Events` filters VM, run, or device before paging and distinguishes raw transfer errors from stream failures. It never renders device contents, pairing records, or GATT values.
- Grant updates do not mutate running process environments. Copyable client settings use the stable guest gateway name.
- `labels` owns method names, inventory tab routes and per-method copy.
