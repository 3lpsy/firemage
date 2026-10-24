/// Seed path of the per-boot script that adds the egress CA to the guest system trust store.
pub(crate) const TRUST_SCRIPT: &str = "firemage/trust-ca.sh";

/// POSIX sh that installs the seeded egress CA as a system anchor and runs the distro tool
/// only when the anchor changed. `root` prefixes every guest path; it is empty in production.
pub(crate) fn script(root: &str) -> String {
    format!(
        "#!/bin/sh\nroot='{}'\n{BODY}",
        root.replace('\'', "'\"'\"'")
    )
}

const BODY: &str = r#"ca="$root/firemage/input/firemage/ca.pem"
[ -r "$ca" ] || exit 0
find_tool() {
    for dir in /usr/sbin /usr/bin /sbin /bin; do
        if [ -x "$root$dir/$1" ]; then tool="$root$dir/$1"; return 0; fi
    done
    return 1
}
target=
if find_tool update-ca-trust; then
    for dir in /etc/pki/ca-trust/source/anchors /etc/ca-certificates/trust-source/anchors; do
        if [ -d "$root$dir" ]; then
            target="$root$dir/firemage-egress.pem"
            set -- "$tool" extract
            break
        fi
    done
fi
if [ -z "$target" ] && find_tool update-ca-certificates; then
    if [ -d "$root/usr/local/share/ca-certificates" ]; then
        target="$root/usr/local/share/ca-certificates/firemage-egress.crt"
    elif [ -d "$root/etc/pki/trust/anchors" ]; then
        target="$root/etc/pki/trust/anchors/firemage-egress.pem"
    fi
    set -- "$tool"
fi
if [ -z "$target" ]; then
    printf '[firemage] no system trust tool; HTTPS clients use SSL_CERT_FILE\n'
    exit 0
fi
if [ "$(cat "$ca")" = "$(cat "$target" 2>/dev/null)" ]; then
    exit 0
fi
tmp="${target%/*}/.firemage-egress.tmp"
rm -f "$tmp"
cat "$ca" >"$tmp" || { rm -f "$tmp"; exit 1; }
chmod 644 "$tmp" || { rm -f "$tmp"; exit 1; }
mv -f "$tmp" "$target" || { rm -f "$tmp"; exit 1; }
# A failed tool run removes the anchor so the next boot retries.
if ! "$@" >/dev/null; then
    rm -f "$target"
    exit 1
fi
"#;

#[cfg(test)]
#[path = "tests/seed_trust_tests.rs"]
mod tests;
