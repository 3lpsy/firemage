# Credentials

Firemage keeps outbound private keys on the host and grants each VM specific uses. The web UI groups keys and certificates, credential providers, secrets, server trust and activity under **Credentials**. Private key material and unlock passphrases are never returned by the API or written into the guest.

Managed keys have one purpose. Import a key separately for each purpose.
Stored and Vault-backed values are covered under [Secrets and providers](#secrets-and-providers).

| Purpose | VM access | Remote configuration |
| --- | --- | --- |
| SSH authentication | A filtered SSH agent socket, public key or user certificate, and SSH configuration | Exact server trust and permitted remote usernames |
| Git signing | A filtered SSH agent socket that signs only the Git namespace | Configure the verifier's allowed signers separately |
| HTTPS client authentication | Host egress proxy presents a client certificate | Exact HTTPS rules and server roots |

These grants cover outbound access. Inbound SSH still uses ordinary asset attachments and service tunnels. Routing aliases select a grant; they do not authorize a destination.

## Host setup

Managed credentials require the worker sandbox and the host OpenSSH tools. Run `firemage doctor --group tools` to check prerequisites. A server running as root must reserve a non-root worker UID and GID, then configure them before granting access:

```toml
[server.credential_workers]
uid = 65534
gid = 65534
max_workers_per_vm = 8
```

Choose IDs appropriate for the host. The values above are examples. The worker limit permits 1 to 32 workers per VM. SSH grants with host-bound authentication enabled and disabled use separate workers even when they share a key.

SSH and Git grants require a Firemage-managed VM network and guest agent. Enable `guest_agent = true` and restart an older VM so it uses the current guest helper. HTTPS grants require a managed network and matching egress rules.

## Import and unlock

Administrators can generate keys or import OpenSSH keys, PEM or DER private keys, and PKCS#12 bundles. An existing secret can be the import source. Public certificates can come from an upload or an asset. Imports validate key type, certificate purpose, validity, key matching and bounded password derivation parameters.

SSH RSA keys and host CAs support 2048 to 4096 bits. HTTPS RSA keys support up to 8192 bits. SSH and Git generation support Ed25519, RSA 3072/4096, and ECDSA P-256/P-384/P-521. HTTPS supports Ed25519, RSA 3072/4096, and ECDSA P-256/P-384; P-521 is not supported for HTTPS. HTTPS generation can create a CSR; import the issued certificate before using it.

```sh
firemage identity import --alias forge --purpose ssh_auth --file ./id_ed25519 --passphrase
firemage identity import --alias signing --purpose git_signing --generate ed25519
firemage identity import --alias build-client --purpose https_client --file ./client.p12 --passphrase
firemage identity validate --alias candidate --purpose ssh_auth --file ./id_ed25519
```

`--passphrase` prompts on the terminal. Do not put passphrases in command arguments. File inputs are limited to 1 MiB; `--file -` reads stdin. `--secret NAME` copies a named secret into protected credential storage. That import does not revoke or remove the original secret or its existing uses.

OpenSSH imports accept LF or CRLF line endings, different base64 line widths,
and surrounding whitespace. Include exactly one complete private-key block.

Managed unlock stores the imported key encrypted at rest and starts authorized workers automatically. `--manual-unlock` retains the encrypted source and requires an operator to unlock it for selected VMs. Manual unlock applies only to those VM workers. Worker exit, VM restart or explicit locking requires another unlock. The UI permits a 60 to 86400 second lifetime or an empty lifetime until worker exit.

```sh
firemage identity unlock forge --vm agent --seconds 3600
firemage identity lock forge --vm agent
firemage identity lock forge --all
```

Catalog creation, editing, rotation, deletion and locking all VMs require an administrator. Owners can inspect their credentials, grant or revoke access to their own VMs, and unlock or lock selected VMs. Administrators do not gain access to another owner's keys through these endpoints. Secrets and credential providers keep their administrator-only restrictions.

## SSH server trust

Create a trust record for one exact host and port. Import a verified public host key, exact `known_hosts` entries, or `@cert-authority` entries. Hashed OpenSSH hostnames are accepted when they match that endpoint. Wildcard host entries and revoked keys are refused.

```toml
# forge-trust.toml
alias = "forge"
[configuration]
kind = "ssh"
host = "git.example.com"
port = 22
mode = "preapproved"
connection = { route = { mode = "direct" } }
```

```sh
firemage server-trust create forge-trust.toml --material ./known_hosts
firemage identity grant forge --vm agent --alias forge --trust forge --user git
```

The trust record selects its own [connection and DNS](EGRESS.md#connections-and-dns).
A proxy route in an API or CLI trust file uses the owned proxy UUID; manifests
resolve proxy aliases. The SSH tunnel must select the same route.

For automatic first use, set `mode = "tofu"` and omit initial material. Firemage connects to the exact endpoint over its configured route and verifies the signed SSH key exchange before storing the first key and its audit record. Subsequent changed keys are denied. First-use enrollment supports raw host keys; import the host certificate authority explicitly for a server that presents only a host certificate.

Host-bound SSH is required by default: signing requests must identify a verified
server key and permitted username. Use `--allow-unbound` only when the loss of
destination enforcement is acceptable. The UI labels that grant **Host-bound off**.
Its supplied SSH configuration still checks the host key, but the agent cannot
verify which destination receives the signature.

A separate warning appears when another grant of the same key can bypass a
grant that requires host binding.

The VM egress policy must contain a TCP tunnel to the trust record's exact hostname and port, using the same upstream route. Firemage connects the guest through that tunnel and verifies the original server hostname and key. A missing tunnel leaves the grant unavailable with a configuration message.

Inside the guest, Firemage supplies:

```sh
ssh -F /run/firemage/credentials/config forge
GIT_SSH_COMMAND='ssh -F /run/firemage/credentials/config' git fetch forge:team/project.git
```

Each grant has its own directory under `/run/firemage/credentials/<alias>/`, containing its agent socket and public configuration. No private key file is injected. Agent forwarding is disabled in the generated SSH configuration.

## Git signing

```sh
firemage identity grant signing --vm agent --alias signing --configure-git
```

The guest helper supplies a Git configuration and signing wrapper for subsequent managed guest sessions. It selects the grant's agent socket and public key. Existing shells may need a new session to receive the updated environment. The signing worker accepts Git signing requests and refuses SSH authentication requests. Commit and tag verification still needs an allowed-signers configuration or the Git hosting service's signing-key registration.

## HTTPS client certificates

Grant a credential with purpose `https_client` to the VM, then select it on an exact HTTPS egress rule. The rule's `client_identity` contains the credential ID and an optional TLS server trust ID. The policy editor exposes both selectors.

Server trust can use system roots plus provided CA certificates, or provided roots only. Client certificates must match the private key and be valid for client authentication. Firemage verifies the server hostname and roots before using the credential. Redirects and other destinations need their own permitted rules; a routing label does not extend the credential's scope.

## Checks and activity

The VM Credentials tab shows grants, readiness, guest configuration and an
Activity button. Run explicit checks from the CLI:

```sh
firemage identity check forge --vm agent --alias forge
firemage identity check forge --vm agent --alias forge --authenticate
```

The SSH readiness check verifies the server key and checks its advertised host-bound capability without offering private credentials. The explicit SSH test authenticates without opening a shell or running a command. The Git test signs and verifies a local message in the Git namespace. The HTTPS test completes TLS handshakes for the configured destinations and checks certificate presentation without sending HTTP requests. A successful TLS handshake does not establish application authorization.

Credential activity records decisions, worker failures and policy changes without key material or passphrases. Filter by VM or credential in the UI, or use:

```sh
firemage identity events --name forge --vm agent --page 1 --per-page 25
journalctl -u firemage.service -f
```

Each owner's activity history retains up to 10000 events. Repeated worker decisions can be grouped. Server trust details show approved and observed fingerprints; a conflicting observation does not replace the approved key.

## Rotation and manifests

Use **Edit** to change a name or description without replacing key material. Rotation publishes a new immutable key revision and closes workers using the old one. Grants stay attached to the credential. Certificate replacement verifies that the new certificate matches the existing protected key. Referenced public assets cannot be edited or deleted in place.

```sh
firemage identity rotate forge --alias forge --purpose ssh_auth --file ./new_id_ed25519 --passphrase
firemage identity certificate forge --file ./id_ed25519-cert.pub
firemage identity public forge --role public-key --output ./forge.pub
```

Manifest exports contain public fingerprints, trust material and grants, never private material or passphrases. Import keys separately before applying. Existing trust must match the manifest's host, port, mode, fingerprints and public material. A trust that differs only in its connection, its route or DNS choice, is updated in place and its workers restart, and a `tofu` trust that has not enrolled takes its first key through the new route. Applying a manifest cannot silently replace an enrolled server key. See [Manifests](MANIFESTS.md#managed-credentials).

## Secrets and providers

Secrets hold stored values or references to Vault fields. Administrators manage
Secrets and providers; list, export and check responses never return their values.
Consumers can use them for guest files or environment, proxy authentication,
request signing and managed-key import. Referenced entries cannot be deleted.

```sh
firemage secret set api-token                         # prompt without echo
firemage secret set signing-key --stdin --no-newline-trim < ./key.pem
firemage secret list
```

`--env VARIABLE` reads a value from the environment. `--stdin` removes one final
line ending; `--no-newline-trim` preserves it. Writing a stored value replaces
any previous Vault source. Guest files and environment receive values at boot;
changing a Secret does not rewrite running guests or previously imported keys.

### Vault sources

Create a bootstrap-token Secret, then a provider file:

```toml
name = "vault"
[source]
kind = "vault-kv"
address = "https://vault.example.com"
token_secret = "vault-token"
connection = { route = { mode = "direct" } }
cache_ttl_seconds = 60
# namespace = "team"
# ca_secret = "vault-ca"
```

```sh
firemage secret set vault-token
firemage credential-provider create --file vault-provider.toml
```

A Secret source names a provider, KV engine, mount, path and string field.
For `secret source`, put these references in a JSON file:

```json
{
  "provider": "vault",
  "engine": "v2",
  "mount": "secret",
  "path": "build/release",
  "field": "token"
}
```

```sh
firemage secret source release-token source.json
firemage secret check release-token
firemage secret refresh release-token
```

Replacing a source requires `--revision N`. KV v2 may pin a positive `version`;
omission reads the latest version. KV v1 has no version selector. Values may
contain multiline PEM. Providers use HTTPS and an explicit connection; their
destination CA is separate from proxy TLS trust.

Saving and listing do not contact Vault. Check reads without exposing the value;
Refresh invalidates cached values. The default cache lifetime is 60 seconds,
configurable from 0 to 300; zero disables completed-value caching. External
rotation appears at refresh or expiry. Failed reads never use stale cached
values. Redirects, missing fields and non-string values are rejected; reads have
a 15-second timeout and a 128 KiB response limit.

Local source, provider or proxy edits invalidate captured dependencies.
Dependencies must end in stored material; cycles are rejected. Manifest apply
orders providers and Secrets before consumers. Exports keep references only.

### AWS providers

`stored-aws` combines access-key, secret-key and optional session-token Secrets.
`ec2-imds-v2` uses a host-authorized metadata profile and its configured route.
Neither reads ambient AWS credentials. See [object storage](MOUNTS.md#object-storage-and-credentials)
for provider and host-profile examples.

An HTTP signing rule can use `kind = "aws_provider"` with `provider`, `region`
and `service`. The provider must belong to the policy owner and produce AWS
credentials. Vault fields can supply the Secrets used by a stored AWS provider.
