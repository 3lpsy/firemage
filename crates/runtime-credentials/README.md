# firemage-runtime-credentials

Manages identity material, server trust, and credential bindings for running VMs. The credential service shares worker and unlock state across requests. Owner checks, process identities, binding revisions and unlock leases fence publication and reconnection. The egress TLS connector retains its owner authority and worker state independently of the host that configured it.
