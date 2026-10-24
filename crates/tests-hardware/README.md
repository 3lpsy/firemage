Pinned Hardware clients, emulated BlueZ and a confined USB/IP transport probe.

- `firemage-test-bluez` serves two adapters on an explicitly supplied private D-Bus. Discovery reveals paired and temporary GATT devices; a private Unix control socket exposes counters, removal, notifications, delayed replies, and daemon-owner restart.
- `firemage-test-ble` uses btleplug 0.11.8 and bluez-async 0.8.2 for scan, read, notification, and read/write/notify journeys. It requires `DBUS_SYSTEM_BUS_ADDRESS`. A process guard bounds synchronous libdbus setup and teardown, exiting with status 124 one second after the cooperative deadline.
- Raw D-Bus probes make forbidden driver/FD/GATT calls and inspect cached values and unsolicited signals. They supplement the pinned client; VM cases compare upstream counters after the actual attempts.
- `ci/build/hardware-ble.sh OUTPUT_DIR` builds the clients and USB/IP probe for Linux x86_64 with static libc and vendored libdbus, then rejects shared-library dependencies. The infrastructure fixture manifest records their hashes and the workspace dependency lock.
- `firemage-test-usbip` runs the production USB/IP parser and confined worker on two inherited streams. Its fixed observer reads pinned test gadget endpoints; its test-only synthetic mode reads an emulated peripheral's state over a third inherited stream for real guest VHCI ISO tests.
- Native acceptance uses an actual private dbus-daemon and pinned client. Real guest isolation and physical hardware compatibility need their separate acceptance lanes.

- `firemage-test-usbfs` confines the test-only USBFS adapter with three inherited descriptors; the disposable parent owns physical device restoration.
