Builds the optional x86_64 hardware guest kernel for raw USB attachment. The pinned
Firecracker baseline plus `hardware.config` retain microVM support and add built-in
USB/IP VHCI, serial, storage, HID, camera, audio and network drivers.
Built-in virtio balloon and free-page reporting support optional memory reclaim
without a userspace guest agent. Devices still
need compatible drivers, firmware and applications. UAS bulk streams are unavailable;
ordinary bulk-only USB storage remains supported.

```sh
FIREMAGE_KERNEL_BUILD_JOBS=2 bash ci/build/hardware-kernel.sh
```

Build prerequisites are GCC, binutils, make, flex, bison, bc, curl, jq, xz, git, libelf
headers and OpenSSL headers. Source and baseline downloads are SHA-256 pinned in
`source.json`. No Cargo or guest module installation is involved. Guest images
own device-node permissions and their hotplug rules.

`FIREMAGE_KERNEL_BUILD_DIR` selects the retained source/object cache, defaulting to
`target/hardware-kernel`. The builder locks that directory. The optional positional
argument selects output, defaulting to `dist/hardware-kernel`.

Output contains `vmlinux`, the final `config`, `build.json` provenance and
`SHA256SUMS`. CI must supply a digest-pinned `TOOLCHAIN_IMAGE`; local builds
record a null toolchain digest plus actual compiler and build-tool versions. Public
provenance records the image digest without its registry address. A build is
not USB acceptance. Test these exact kernel bytes with the privileged disposable
infrastructure fixture before release. CI stores a build with `kernel.yml` and
imports it into releases through the pin in `.forgejo/ci.toml`, never this script.
