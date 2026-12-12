# firemage-guest-control

Runs the Linux guest control service, the mount data service and the workload supervisor. Mount changes are generation-checked. Blocking mounts gate boot, and a shutdown freezes writers and drains outbound bindings against one deadline. The progress socket serves status and wait commands independently of the data path.

The control service also projects credentials and manages expiring USB handoffs. Boot-time volume setup identifies exactly one disk by its ext4 label and mounts it with device nodes and set-ID execution disabled.
