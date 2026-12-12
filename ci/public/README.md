# Public builds

Unsigned builds from this source tree with upstream tools only: Rust through rustup, crates from
crates.io and the browser SDK the web UI pins from the public npm registry. They need no private
service, credential or `.env`, and `.github/workflows/build.yml` runs them on GitHub.

- `tools.sh` adds the `wasm32-unknown-unknown` and `x86_64-unknown-linux-musl` targets and installs
  the wasm-bindgen CLI that `Cargo.lock` pins.
- `build.sh` builds the web UI into `dist/webui`, the static musl guest helper and the host binary
  that embeds both, then writes `firemage-linux-x86_64` and `firemage-guest-linux-x86_64`, each with
  its `.sha256`, to `target/public/`. The host links the system OpenSSL; on Debian or Ubuntu
  install `musl-tools`, `libssl-dev` and `pkg-config` first.
- `release.sh DIR` runs on a `v<version>` tag in GitHub Actions and creates that tag's release from
  `DIR`; a release that already exists is left as it was published.

```sh
bash ci/public/tools.sh && bash ci/public/build.sh
```

Not built here: the optional hardware guest kernel, which takes long and is built with
`ci/build/hardware-kernel.sh`; container images, since Firemage ships none; and real-guest
acceptance, which needs nested KVM and a privileged disposable host.
