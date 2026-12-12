# firemage-guest-session

The Linux guest terminal accepts host connections over vsock, starts shells on pseudoterminals and reconnects clients to named sessions with bounded replay. The main workload can register its own terminal and console. New sessions inherit the hardware environment and join the workload freezer when configured.
