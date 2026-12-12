use super::SCRIPT;
use std::os::unix::process::CommandExt;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn signal_interrupts_active_and_keepalive_waits_without_host_wide_signals() {
    for idle in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let ready = root.path().join("ready");
        let delivered = root.path().join("term");
        let signals = root.path().join("signals");
        let script = root.path().join("init.sh");
        let setup = r#"set -eu
kill() {
    printf '%s\n' "$*" >> "$SIGNALS"
    case "$*" in *-1*) return 99;; esac
    if [ "$1" = -TERM ]; then command kill "$@"; fi
}
sync() { :; }
reboot() { printf 'unexpected reboot\n' >> "$SIGNALS"; }
"#;
        // Readiness comes from the waited-on child, so the signal always finds a workload to stop.
        let tail = if idle {
            "firemage_finished=1\nwhile :; do firemage_run /bin/sh -c 'printf ready > \"$READY\"; exec sleep 3600'; done\n"
        } else {
            "firemage_run /bin/sh -c 'trap '\"'\"'sleep .02; printf done > \"$DELIVERED\"; exit 0'\"'\"' TERM; printf ready > \"$READY\"; while :; do sleep .02 & wait \"$!\"; done'\n"
        };
        std::fs::write(
            &script,
            format!(
                "{setup}{}{tail}",
                SCRIPT
                    .replace("sleep 10", "sleep .2")
                    .replace("sleep 2", "sleep .02")
                    .replace("/firemage/output", root.path().to_str().unwrap())
            ),
        )
        .unwrap();
        let mut child = Command::new("/bin/sh")
            .arg(script)
            .env("READY", &ready)
            .env("DELIVERED", &delivered)
            .env("SIGNALS", &signals)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !ready.exists() && Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let was_ready = ready.exists();
        if was_ready {
            assert!(
                Command::new("kill")
                    .args(["-INT", &child.id().to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let result = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() >= deadline {
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .status();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            was_ready && result.is_some(),
            "shutdown did not settle, idle={idle}"
        );
        assert_eq!(result.unwrap().code(), Some(130));
        let signals = std::fs::read_to_string(signals).unwrap();
        assert!(
            signals.contains("-TERM ") && !signals.contains("-1") && !signals.contains("reboot"),
            "{signals}"
        );
        if !idle {
            assert_eq!(std::fs::read(delivered).unwrap(), b"done");
        }
    }
}
