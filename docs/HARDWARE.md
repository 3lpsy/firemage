# Hardware

Hardware forwarding is optional. A host administrator enables a backend, enrolls
an observed device, and grants it to an exact VM. VM owners can remove or narrow
existing grants and change traffic recording. They cannot add devices.
No backend configuration means no host hardware polling or forwarding workers.

| Method | Guest access | Guest prerequisites |
| --- | --- | --- |
| Raw USB | Exclusive attachment of a whole physical USB device | Firemage guest helper, VHCI and the device's kernel driver |
| usbmuxd | Selected device services and pairing records | Compatible client and a managed VM network |
| Bluetooth | Selected BlueZ discovery and GATT operations | Compatible D-Bus client and a managed VM network |

Each grant names one access profile, which must match the device's method:

| Access | Method | Scope |
| --- | --- | --- |
| `raw-usb` | Raw USB | Exclusive whole-device USB attachment |
| `usbmuxd` | usbmuxd | Selected device services and its host pairing record |
| `observe` | Bluetooth | Selected Bluetooth device properties and discovery |
| `device` | Bluetooth | Bluetooth observation, connections and ordinary GATT operations |

Raw USB works without a VM network. usbmuxd and Bluetooth work with the normal
guest kernel; they do not expose a USB controller or the full host BlueZ API.

## Host setup

The privileged Firemage host manages raw USB ownership through Linux USBFS.
A confined non-root adapter receives an open descriptor for the selected device;
a separate worker validates the USB/IP stream. Host code retains device selection,
hub-port exclusion and driver restoration. No host USB/IP module or public
USB/IP listener is needed.

Configure usbmuxd, Bluetooth pairing and service-account permissions separately.
Firemage does not power adapters, pair devices, install host packages, or change
system D-Bus policy. The Bluetooth account must exist in the host account database
and have permission to use BlueZ on the system bus.

```toml
[server.hardware]
uid = 1000
gid = 1000

[server.hardware.raw_usb]
enabled = true

[server.hardware.usbmuxd]          # socket = "/run/usbmuxd"

[server.hardware.bluetooth]        # socket = "/run/dbus/system_bus_socket"
# peer_uid = 0
# adapters = ["12:34:56:78:9A:BC"]
```

Each backend table is optional. `raw_usb` enables whole-device attachment;
`usbmuxd` forwards device services through the host's usbmuxd. Firemage still
accepts the older `usbip` and `usb` table names. `uid` and `gid` stay explicit:
use a dedicated non-root account, separate from service-map workers. Replacing
the usbmuxd socket retires its observations and sessions. Bluetooth also requires
`/usr/bin/dbus-daemon`; its confined compatibility bus has no host system-bus
socket or activation services.

### Socket identity

Socket paths default as shown. Without `peer_uid`, Firemage inspects the path
itself and expects the socket owner as the peer. Every parent directory must be
owned by root or that owner and not be group/other writable, and the listener's
`SO_PEERCRED` uid must match. The owner may not be the hardware `uid`, the
service-map `worker_uid` or the jailer range. The identity is pinned to the socket
inode: a changed owner on the same inode fails, and only a replaced socket is
discovered again. Pins live in memory, so a restart discovers afresh; set
`peer_uid` to lock the identity across restarts. A set `peer_uid` is enforced
exactly and bypasses the reserved identities. Run as root, `firemage doctor`
connects to each configured socket the same way and closes without sending
data; it also checks raw USB, the hardware account and `dbus-daemon`.

Without `adapters`, Bluetooth uses every BlueZ adapter with a kernel
`/org/bluez/hciN` path (up to 16), re-read on each inventory refresh. Raw USB
then refuses every such adapter; list `adapters` to exclude one. An empty list is
rejected. Administrators see the socket, the peer uid connections are held to, its source
and the last failure in the `host` block of each capability (`firemage hardware list`);
other users never receive it. For older servers, use the configuration schema shipped with that release.

Backend configuration requires a host service restart. It is excluded from
managed server configuration updates and portable VM definitions. Direct
initialization stores these settings in its private data-directory configuration.

## Sharing devices between processes

Server and direct instances use host-wide locks to prevent raw attachment from
conflicting with usbmuxd or Bluetooth forwarding. A privileged instance creates
these locks automatically. Non-root instances use read-only shared lock files;
these files grant no device access. Non-root forwarding, and brokers without
trustworthy physical-device metadata, exclude all concurrent raw USB leases.

For a non-root service-only deployment, a host administrator must provision the
locks before startup. Add `/etc/tmpfiles.d/firemage-hardware.conf`:

```text
d /run/firemage-usbip 0755 root root - -
f /run/firemage-usbip/admission 0644 root root - -
f /run/firemage-usbip/unknown-services 0644 root root - -
f /run/firemage-usbip/raw-leases 0644 root root - -
```

Run `systemd-tmpfiles --create /etc/tmpfiles.d/firemage-hardware.conf` as root.
The configuration recreates missing files after reboot because `/run` is
volatile. Keep existing files while any Firemage instance runs; deleting or
replacing a lock file would break coordination between processes.

## Raw USB

Use Hardware → Raw USB to enroll a current observation, then grant `raw-usb`
access to a VM. Enrollment pins the device descriptors and identity. A unique
serial can support a persistent identity. Other devices use a temporary
observation that expires when continuity is lost; a new device at the same host
port is not the same authorization.

In direct mode, a durable device can be enrolled with
`hardware enroll usb:VID:PID:SERIAL --alias NAME`. VID and PID are hexadecimal;
the serial must match exactly one current device. This resolves and pins its
current descriptors. It does not grant wildcard access to matching products.

Raw attachment transfers the entire physical device away from host applications.
A device cannot simultaneously belong to another VM or another forwarding
method. Busy or unverifiable host resources are refused. Safely unmount guest
storage before revocation. Revocation disconnects the guest stream immediately;
Firemage restores the original host driver only after checking device identity.
A changed or missing device cannot authorize a different device's driver change.

Restoration reprobes the saved host drivers and verifies their configuration and
interface alternates. Drivers choose their restored state; Firemage cannot
recreate an application's previous streaming session. If that state does not
match, the attachment stays recovery-pending and may need host-side recovery.

The optional Firemage hardware kernel includes VHCI and common USB serial,
storage, HID, video, audio, network and Bluetooth drivers. Select it in the VM
kernel picker before starting the VM. Changing the kernel requires a VM restart.
After a compatible guest has booted, grants attach and detach live. An
incompatible running guest is rejected before host driver takeover.

Guest software uses its normal device interfaces, such as serial ports, block
devices or video devices. Raw USB needs no client environment variables. Guest
udev rules and device groups determine which non-root processes may use a device;
Firemage does not make device nodes world-writable. Root inside the guest remains
untrusted. Host-side grants and stream revocation enforce authorization.

For a udev-based image, create a `hardware` group, add the workload user, and
place rules like these in `/etc/udev/rules.d/99-firemage-usb.rules`:

```udev
ACTION=="add|change", SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", KERNELS=="vhci_hcd.*", GROUP="hardware", MODE="0660"
ACTION=="add|change", SUBSYSTEM=="tty|block|video4linux|sound|hidraw|input", KERNELS=="vhci_hcd.*", GROUP="hardware", MODE="0660"
```

Keep only the device classes the workload needs. Run the image's udev daemon
before launching the workload and keep it running for live attachments. These
rules match VHCI ancestry, leaving unrelated guest devices unchanged. A one-time
`chmod` at boot cannot cover devices added later. See the
[udev rule reference](https://github.com/systemd/systemd/blob/v259/man/udev.xml).

Device support depends on guest drivers, firmware and USB/IP compatibility. USB hubs cannot be attached;
grant their connected devices individually. USB bulk streams are not
supported; the shipped kernel disables UAS and uses bulk-only storage when the
device supports it. ISO transfers preserve packet data, errors and cancellation;
USBFS/VHCI does not guarantee exact USB frame timing. Interrupt and ISO polling
use the device's advertised interval; custom intervals are rejected. Devices
that depend on exact timing need separate compatibility checks.
Attaching a USB Bluetooth adapter raw gives the guest its own
adapter and Bluetooth stack, independently of filtered BlueZ forwarding.

## usbmuxd

Use Hardware → usbmuxd to enroll a device that the host's usbmuxd reports, then
grant `usbmuxd` access to a VM. The identity is the device UDID and is always
persistent. The host keeps the USB device and its driver; the guest reaches a
filtered usbmuxd endpoint that exposes only granted devices, their services and
pairing records. Clients need a managed VM network and `USBMUXD_SOCKET_ADDRESS`.

Raw USB and usbmuxd cannot use the same physical device at once; while one
method holds it, the other refuses it. Enroll a device used both ways once per
method, under two aliases.

A usbmuxd grant permits device control and pairing credential reads. The guest
can retain credentials. Revocation cannot rotate copied keys, undo device
operations, or close another independently authorized route. Keep client-created
relay listeners inside the guest and scoped to the applications that need them.

## Bluetooth

Use Hardware → Bluetooth to discover and enroll devices on the configured
adapters, then grant `observe` or `device` access. Discovery is an explicit
30-second action. Inventory reads do not start a scan. Paired identities can be
persistent. Temporary grants expire when observation continuity is lost;
reusing an address does not restore authority.

Bluetooth device control can affect profiles BlueZ connects automatically.
Pairing, adapter mutation, agent/profile registration, server roles, audio/HID
forwarding and FD-based GATT operations are unavailable through this broker.
Ordinary ReadValue, WriteValue and notifications are supported. Firemage refuses
to take over a connection it did not establish. GATT operations require the VM's
current controlling connection, and notification values require its active
subscription. An external reconnect reports Busy. Descriptor values use explicit
reads.

## Service clients

usbmuxd and Bluetooth reach the guest through exact gateway ports. An isolated
managed VM network can admit these ports while retaining its other restrictions.
Adding a managed network requires a VM restart. The VM Hardware tab and
`firemage vm hardware env VM` show client settings:

```sh
export USBMUXD_SOCKET_ADDRESS=tcp://gateway.firemage.internal:PORT
export DBUS_SYSTEM_BUS_ADDRESS=tcp:host=gateway.firemage.internal,port=PORT
```

Firemage sets these variables in the guest for each granted method. A boot's
`environment.sh` carries the grants that exist at start, so the main workload,
userdata and the guest helper inherit them. A grant or revoke while the VM runs
reaches new `vm shell`, web terminal and named sessions through guest control
within about a second; a revoked name is unset. Running processes keep the
environment they started with.

| Process | Grant at start | Grant changed while running |
| --- | --- | --- |
| `vm shell`, web terminal, new named sessions | set | updated |
| Main workload, userdata | set | after a restart |
| Other processes | inherited from their parent | inherited from their parent |
| BYO init without guest control | when it sources `environment.sh` | after a restart |

A VM `environment` value with the same name wins and is never changed. Setting
`DBUS_SYSTEM_BUS_ADDRESS` redirects every guest system-bus client to the filtered
Bluetooth broker; a guest that runs its own system bus can override the name in
the VM `environment`. Guest images must resolve `gateway.firemage.internal` or
use the corresponding gateway address supported by their client.

Service grants and recording apply live. Sessions close on revoke, pause,
restore, device loss or backend change. Reserved service ports survive VM
restart and last detach/reattach. Clone/import creates no hardware grants;
ownership changes clear the old owner's grants.

Server mode supports live control while VMs run. Separate direct commands share
validation and can preconfigure persistent grants, but the data-directory lock
prevents a second process from editing a running foreground runtime. Temporary
observations cannot survive separate direct invocations.

## Monitoring and limits

Availability, active transport counts and byte totals are transient. Event
recording defaults off. It stores typed operations, verdicts, device/VM/run
identifiers, timing and byte totals. Raw USB also records submitted and completed
transfer counts, transfer errors and stream failures. It never stores pairing records, keys,
certificates, GATT values or USB payloads. Encrypted device actions remain opaque.

There are at most 16 grants per VM. Each runtime supports eight raw attachments
across its VMs, including attachments awaiting cleanup. Each uses two workers
from the fixed 16-worker budget. Raw USB transfer framing is descriptor-aware
and bounded, including pending transfers and cancellation records. usbmuxd
requests are bounded at 64 KiB and replies at 1 MiB; Bluetooth messages at 1 MiB
and GATT values at 64 KiB. These limits are fixed; VM definitions cannot raise them.

Check compatibility with the actual peripheral. Fixture tests do not establish
support for every webcam, audio device or radio.

## Compatibility

Upgrade clients with the server: 0.20 and older clients fail on most hardware
commands and `vm hardware env` against this server. Newer clients read VM
hardware status from older servers, and the inventory from 0.19 and 0.20, but
not their recorded events.

Older servers reject the `raw_usb` and `usbmuxd` configuration names. A table
given under both its old and new name fails at startup.

VMs started before 0.22 run a guest helper without live hardware variables; they
get them, at boot and on change, after a restart.
