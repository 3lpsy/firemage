# view-hardware

Optional host device inventory with Raw USB, usbmuxd and Bluetooth tabs at `#hardware/{raw-usb,usbmuxd,bluetooth}`. Bare and unknown tab routes open Raw USB.

- Administrators enroll observed identities, start bounded Bluetooth discovery, rename devices, and remove unused enrollments.
- Owners see only authorized devices and VM references. The server enforces every permission and revision check.
- `#hardware/devices/{id}` shows access, usage, and recorded operations. Grant links open the shared full-page editor.
- Disabled backends show host prerequisites; configuration requires a host service restart.
- Each tab shows only its method's capability, enrolled devices and observations. Device pages link back to their tab.
