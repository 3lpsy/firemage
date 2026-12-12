// Shell-only init uses existing image tools; the mounted path hands off to the Rust supervisor.
pub(super) const SCRIPT: &str = r#"firemage_shutdown=0
firemage_finished=0
firemage_pending=0
firemage_child=
firemage_run() {
    # A signal between the fork and recording $! would find no child to stop, so it waits.
    trap 'firemage_pending=1' INT TERM
    "$@" <&0 &
    firemage_child=$!
    trap firemage_shutdown_now INT TERM
    [ "$firemage_pending" = 0 ] || firemage_shutdown_now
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
mod tests;
