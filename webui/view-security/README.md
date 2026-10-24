Host isolation view in the VM inspector's Isolation tab.

- Shows jailed, trusted, or externally managed host process ownership separately from guest privileges; the Isolation tab lists the limits with the deck's labels and units (MiB, %).
- Provides the guided creation mode selector and edits jailed process limits while preserving the full VM spec.
- Isolation mode is fixed at creation; the server enforces deployment policy and validates limits.
- Running jailed VMs can change CPU quota; other host limits remain disabled until stopped. Saves retain the original spec revision.
