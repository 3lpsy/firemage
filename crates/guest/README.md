# firemage-guest

The statically linked guest executable starts the services requested by the host. Managed control uses vsock port 1023, terminals 1022, mounts 1021 and USB 1020. Legacy terminal 1024 and mount 1025 remain supported. Listeners accept only host CID 2.

- [guest-control](../guest-control) handles mount synchronization, workload shutdown, credential projection, USB devices and volumes.
- [guest-session](../guest-session) runs the terminal listener and manages shells and the main workload terminal.
- [guest-network](../guest-network) installs the guest network configuration.
- [asset-install](../asset-install) installs assets and files before the workload starts.
