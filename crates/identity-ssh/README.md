# identity-ssh

Filtered SSH agent for managed SSH authentication and Git signing keys, run in a confined worker around the host's OpenSSH `ssh-agent`.

- `SshWorker::launch` takes 1 to 32 unlocked `KeyLoad`s with unique binding IDs. `connect(binding)` returns a socket to the filter for one loaded binding. `events()` reports every sign and session-bind decision.
- `Policy::validate` checks one grant: UUIDs, the key or OpenSSH user certificate (signature, signed validity and principals, no critical options), an exact server name, 1 to 32 usernames and approved host keys or CAs. Git signing grants carry no host, user or certificate.
- One worker never mixes purposes or host-bound modes. Each key is loaded with the comment `firemage-managed`. Host-bound grants also get `restrict-destination-v00@openssh.com` constraints for every permitted user and host, 128 KiB at most.
- `AgentConnection::authorize` allows only identity listing, signing and the `session-bind@openssh.com` extension. A list returns only the granted key. Agent forwarding, RSA SHA-1 and DSA are refused.
- SSH signatures must be user authentication for a permitted username, with the algorithm matching the key. Host-bound grants require `publickey-hostbound-v00@openssh.com`, a session bound to an approved host key or certificate, and a matching session ID. Git signatures must be `SSHSIG` in the `git` namespace with a SHA-256 or SHA-512 digest.
- Requests through one worker are spaced 20 ms apart. An agent connection closes after 300 idle seconds, and a worker holds 32 connections at most.
- The worker (`run_inherited`, `--internal-identity-ssh-worker`) starts `/ssh-agent` with no core dumps, 384 MiB and `PR_SET_PDEATHSIG`, then confines itself on a private bus profile. `worker-sandbox` checks that the host `ssh-agent` is root-owned.
- `check_git` signs and verifies a random Git challenge. `check_ssh` authenticates with the host's root-owned `/usr/bin/ssh` over a caller-supplied stream and runs no remote command. Only two `check_ssh` calls run at once.
- `tests/worker_fixture.rs` covers the confined SSH and Git protocols against a real `sshd`. It is ignored by default because OpenSSH signing needs a passwd entry for the test user.
