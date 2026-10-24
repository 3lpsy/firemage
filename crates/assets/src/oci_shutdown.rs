// Shell-only init uses existing image tools; the mounted path hands off to the Rust supervisor.
pub(super) const SCRIPT: &str = r#"firemage_shutdown=0
firemage_finished=0
firemage_child=
firemage_run() {
    "$@" <&0 &
    firemage_child=$!
    wait "$firemage_child"
    firemage_result=$?
    firemage_child=
    return "$firemage_result"
}
firemage_shutdown_now() {
    [ "$firemage_shutdown" = 0 ] || return
    firemage_shutdown=1
    trap '' INT TERM
    trap - EXIT
    set +e
    printf '[firemage] shutdown requested; terminating workload\n'
    if [ "$$" -eq 1 ]; then
        kill -TERM -1 2>/dev/null
    elif [ -n "$firemage_child" ]; then
        kill -TERM "$firemage_child" 2>/dev/null
    fi
    sleep 10
    printf '[firemage] shutdown grace ended; killing remaining workload tasks\n'
    if [ "$$" -eq 1 ]; then
        kill -KILL -1 2>/dev/null
    elif [ -n "$firemage_child" ]; then
        kill -KILL "$firemage_child" 2>/dev/null
    fi
    sleep 2
    if [ "$firemage_finished" = 0 ]; then
        mkdir -p /firemage/output
        printf '130\n' > /firemage/output/exit-code
    fi
    printf '[firemage] stopping guest\n'
    sync
    if [ "$$" -eq 1 ]; then
        reboot -f
        while :; do sleep 3600; done
    fi
    exit 130
}
trap firemage_shutdown_now INT TERM
"#;

#[cfg(test)]
#[path = "tests/oci_shutdown_tests.rs"]
mod tests;
