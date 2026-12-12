#!/usr/bin/env bash
set -euo pipefail

# The toolchain image carries these; its check stage refuses to publish an image without them.
tools=(
    /usr/bin/ssh
    /usr/bin/ssh-agent
    /usr/bin/ssh-keygen
    /usr/sbin/sshd
    /usr/sbin/useradd
)
credential_tests_is_root() {
    (( EUID == 0 ))
}

credential_test_tools() {
    missing=()
    for tool in "${tools[@]}"; do
        if [[ ! -f $tool || ! -x $tool ]]; then
            missing+=("$tool")
        fi
    done
    if (( ${#missing[@]} )); then
        echo "Credential protocol fixtures need ${missing[*]}; run them in the toolchain image (\`just docker-cargo-test-crates\`)." >&2
        exit 1
    fi

    if credential_tests_is_root; then
        if ! getent passwd firemage-ci >/dev/null; then
            password_hash=$(openssl rand -hex 32 | openssl passwd -6 -stdin)
            useradd --system --no-create-home --no-log-init --home-dir /tmp \
                --shell /bin/sh --password "$password_hash" firemage-ci
            unset password_hash
        fi
        [[ $(id -u firemage-ci) != 0 && $(id -g firemage-ci) != 0 ]] \
            || { echo 'firemage-ci must be an unprivileged test account.' >&2; exit 1; }
        [[ $(getent passwd firemage-ci | cut -d: -f7) == /bin/sh ]] \
            || { echo 'firemage-ci must use /bin/sh for the SSH protocol fixture.' >&2; exit 1; }
        install -d -m 0755 /run/sshd
    fi
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    credential_test_tools
fi
