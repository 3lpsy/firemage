use super::{
    detach::{DetachKeys, DetachMatcher, InterruptMode},
    outcome::{Label, Outcome, attach_hint, lost, printable, report},
    terminal::{clamp_size, ensure_interactive},
};
use clap::Parser;
use firemage_client::DetachReason;

fn shell_args(argv: &[&str]) -> Result<super::ShellArgs, clap::Error> {
    let cli = crate::args::Cli::try_parse_from(argv)?;
    let crate::args::Command::Resource(crate::args::Resource::Vm(crate::vm::Command::Shell(args))) =
        cli.command
    else {
        panic!("expected vm shell");
    };
    Ok(args)
}

#[test]
fn command_after_double_dash_keeps_hyphen_arguments() {
    let cli = crate::args::Cli::try_parse_from([
        "firemage", "vm", "shell", "web", "--user", "nobody", "--", "ls", "-la", "--color",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(crate::vm::Command::Shell(args))) =
        cli.command
    else {
        panic!("expected vm shell");
    };
    assert_eq!(args.id, "web");
    assert_eq!(args.user.as_deref(), Some("nobody"));
    assert_eq!(args.command, ["ls", "-la", "--color"]);
    let request = args.request((50, 120));
    assert_eq!(request.command.unwrap(), ["ls", "-la", "--color"]);
    assert_eq!((request.rows, request.cols), (Some(50), Some(120)));
    let cli = crate::args::Cli::try_parse_from(["firemage", "vm", "shell", "web"]).unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(crate::vm::Command::Shell(args))) =
        cli.command
    else {
        panic!("expected vm shell");
    };
    assert!(!args.request((24, 80)).is_override());
}

#[test]
fn non_terminal_stdin_is_refused() {
    assert!(ensure_interactive(false).is_err());
    assert!(ensure_interactive(true).is_ok());
}

#[test]
fn exit_codes_follow_the_guest_then_signals_then_255() {
    let exited = |code, signal| Outcome::Exited { code, signal };
    assert_eq!(exited(Some(0), None).exit_code(), 0);
    assert_eq!(exited(Some(7), None).exit_code(), 7);
    assert_eq!(exited(None, Some(9)).exit_code(), 137);
    assert_eq!(exited(None, None).exit_code(), 255);
    assert_eq!(Outcome::Signal(libc::SIGTERM).exit_code(), 143);
    for (code, signal) in [
        (Some(256), None),
        (Some(-1), None),
        (None, Some(0)),
        (None, Some(i32::MAX)),
    ] {
        assert_eq!(exited(code, signal).exit_code(), 255, "{code:?} {signal:?}");
    }
}

#[test]
fn window_size_is_clamped_and_zero_means_unknown() {
    assert_eq!(clamp_size(0, 0), (24, 80));
    assert_eq!(clamp_size(40, 0), (24, 80));
    assert_eq!(clamp_size(50, 2000), (50, 1000));
    assert_eq!(clamp_size(1, 1), (1, 1));
}

#[test]
fn printed_errors_drop_terminal_controls() {
    assert_eq!(
        printable("bad\x1b]0;title\x07user\r\nnext\u{9b}2J"),
        "bad?]0;title?user?\nnext?2J"
    );
}

#[test]
fn session_flags_reach_the_request_and_detach_keys_need_a_session() {
    let args = shell_args(&["firemage", "vm", "shell", "web", "--session", "work"]).unwrap();
    let request = args.request((24, 80));
    assert_eq!(request.session.as_deref(), Some("work"));
    assert!(!request.is_override() && !args.is_override());
    assert_eq!(
        args.detach_keys().unwrap(),
        DetachKeys::parse("ctrl-p,ctrl-q").unwrap()
    );
    // A usage error, so the CLI exits 2 before connecting.
    let argv = ["firemage", "vm", "shell", "web", "--detach-keys", "ctrl-a"];
    let error = shell_args(&argv).err().unwrap();
    assert_eq!(
        error.kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
    let argv = [
        "firemage",
        "vm",
        "shell",
        "web",
        "--session",
        "w",
        "--detach-keys",
        "",
    ];
    assert_eq!(shell_args(&argv).unwrap().detach_keys().unwrap(), None);
    let ephemeral = shell_args(&["firemage", "vm", "shell", "web"]).unwrap();
    assert_eq!(ephemeral.detach_keys().unwrap(), None);
    let cli =
        crate::args::Cli::try_parse_from(["firemage", "vm", "session", "kill", "web", "work"]);
    assert!(cli.is_ok());
}

#[test]
fn a_positional_name_is_shorthand_for_session() {
    let argv = [
        "firemage",
        "vm",
        "shell",
        "web",
        "claude",
        "--detach-keys",
        "",
    ];
    let args = shell_args(&argv).unwrap();
    assert_eq!(args.request((24, 80)).session.as_deref(), Some("claude"));
    assert_eq!(args.detach_keys().unwrap(), None);
    let argv = [
        "firemage", "vm", "shell", "web", "work", "--user", "nobody", "--", "htop",
    ];
    let request = shell_args(&argv).unwrap().request((24, 80));
    assert_eq!(
        (request.session.as_deref(), request.user.as_deref()),
        (Some("work"), Some("nobody"))
    );
    assert_eq!(request.command.unwrap(), ["htop"]);
    let argv = ["firemage", "vm", "shell", "web", "claude", "--session", "x"];
    assert!(shell_args(&argv).is_err());
}

#[test]
fn detach_keys_follow_docker_syntax() {
    let keys = |text| {
        DetachKeys::parse(text)
            .unwrap()
            .map(|keys| format!("{keys:?}"))
    };
    assert_eq!(keys("ctrl-p,ctrl-q"), Some("DetachKeys([16, 17])".into()));
    assert_eq!(keys("ctrl-],x"), Some("DetachKeys([29, 120])".into()));
    assert_eq!(keys("ctrl-@,ctrl-_"), Some("DetachKeys([0, 31])".into()));
    assert_eq!(keys(""), None);
    for invalid in [
        "ctrl-",
        "ctrl-1",
        "ctrl-P",
        "ab",
        ",",
        "é",
        "a,a,a,a,a,a,a,a,a",
        "\x01",
    ] {
        assert!(DetachKeys::parse(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn matcher_holds_a_prefix_and_forwards_it_when_the_sequence_breaks() {
    let mut matcher = DetachMatcher::new(
        DetachKeys::parse("ctrl-p,ctrl-q").unwrap(),
        InterruptMode::Detach,
    );
    assert_eq!(matcher.feed(b"ls\x10"), (b"ls".to_vec(), false));
    assert!(matcher.is_holding());
    assert_eq!(matcher.feed(b"x"), (b"\x10x".to_vec(), false));
    // A lone prefix is released by the hold timeout.
    assert_eq!(matcher.feed(b"\x10"), (vec![], false));
    assert_eq!(matcher.flush(), b"\x10");
    assert!(!matcher.is_holding());
    // A sequence split across reads still detaches; bytes after it are dropped.
    assert_eq!(matcher.feed(b"a\x10"), (b"a".to_vec(), false));
    assert_eq!(matcher.feed(b"\x11rest"), (vec![], true));
    assert_eq!(matcher.feed(b"\x10\x10\x11"), (b"\x10".to_vec(), true));
    // A repeated key falls back to the longest matching suffix.
    let mut repeated =
        DetachMatcher::new(DetachKeys::parse("a,a,b").unwrap(), InterruptMode::Detach);
    assert_eq!(repeated.feed(b"xaaab"), (b"xa".to_vec(), true));
    assert_eq!(repeated.feed(b"aaa"), (b"a".to_vec(), false));
    assert_eq!(repeated.flush(), b"aa");
    let mut off = DetachMatcher::new(None, InterruptMode::Forward);
    assert_eq!(off.feed(b"\x10\x11"), (b"\x10\x11".to_vec(), false));
}

#[test]
fn detach_outcomes_exit_zero_only_when_requested() {
    assert_eq!(Outcome::Detached(DetachReason::Requested).exit_code(), 0);
    for reason in [DetachReason::TakenOver, DetachReason::Slow] {
        let outcome = Outcome::Detached(reason);
        assert_eq!(outcome.exit_code(), 255);
        assert!(report(&outcome, "web", &work()).contains("--session work"));
    }
    let exited = Outcome::Exited {
        code: Some(3),
        signal: None,
    };
    assert!(report(&exited, "web", &work()).contains("exited (code 3) and was removed"));
}

fn work() -> Label {
    Label::Named("work".into())
}

#[test]
fn main_reports_name_vm_attach_and_the_vm_kind() {
    let persistent = Label::Main { is_job: false };
    let job = Label::Main { is_job: true };
    let exited = Outcome::Exited {
        code: Some(3),
        signal: None,
    };
    assert_eq!(exited.exit_code(), 3);
    assert_eq!(
        report(&exited, "agent", &persistent),
        "[main process exited (code 3); the VM keeps running]"
    );
    assert!(report(&exited, "agent", &job).contains("the run is finishing"));
    let taken = Outcome::Detached(DetachReason::TakenOver);
    assert!(report(&taken, "agent", &persistent).contains("`firemage vm attach agent`"));
    let requested = Outcome::Detached(DetachReason::Requested);
    assert_eq!(
        report(&requested, "agent", &persistent),
        "[detached from the main process]\nreattach with `firemage vm attach agent`"
    );
    assert!(lost("agent", &persistent).contains("`firemage vm attach agent`"));
    assert!(lost("agent", &job).contains("`firemage vm wait agent --exit-code`"));
    assert!(lost("web", &work()).contains("--session work"));
}

#[test]
fn attach_takes_only_a_vm_and_detach_keys() {
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "vm",
        "attach",
        "agent",
        "--detach-keys",
        "ctrl-a",
    ]);
    let crate::args::Command::Resource(crate::args::Resource::Vm(crate::vm::Command::Attach(args))) =
        cli.unwrap().command
    else {
        panic!("expected vm attach");
    };
    let plan = args.plan().unwrap();
    assert!(plan.request.main && plan.request.validate().is_ok());
    assert_eq!(plan.detach, DetachKeys::parse("ctrl-a").unwrap());
    assert_eq!(plan.interrupt, InterruptMode::Detach);
    let extra = crate::args::Cli::try_parse_from(["firemage", "vm", "attach", "agent", "--", "sh"]);
    assert!(extra.is_err());
}

#[test]
fn interrupt_modes_default_by_session_and_validate_before_connecting() {
    for session in [vec!["work"], vec!["--session", "work"]] {
        let mut argv = vec!["firemage", "vm", "shell", "web"];
        argv.extend(session);
        assert_eq!(
            shell_args(&argv).unwrap().plan().unwrap().interrupt,
            InterruptMode::Detach
        );
        argv.extend(["--interrupt", "forward"]);
        assert_eq!(
            shell_args(&argv).unwrap().plan().unwrap().interrupt,
            InterruptMode::Forward
        );
    }
    let argv = ["firemage", "vm", "shell", "web"];
    assert_eq!(
        shell_args(&argv).unwrap().plan().unwrap().interrupt,
        InterruptMode::Forward
    );
    for mode in ["detach", "forward"] {
        let mut args = argv.to_vec();
        args.extend(["--interrupt", mode]);
        assert_eq!(shell_args(&args).unwrap().plan().is_ok(), mode == "forward");
    }
    for keys in ["ctrl-c", "ctrl-p", "ctrl-p,ctrl-c", "a,ctrl-c"] {
        let argv = [
            "firemage",
            "vm",
            "shell",
            "web",
            "work",
            "--detach-keys",
            keys,
        ];
        assert!(shell_args(&argv).unwrap().plan().is_err());
        let mut forward = argv.to_vec();
        forward.extend(["--interrupt", "forward"]);
        assert!(shell_args(&forward).unwrap().plan().is_ok());
    }
    for (mode, keys, valid) in [
        ("detach", "ctrl-p", false),
        ("forward", "ctrl-p", true),
        ("detach", "", true),
    ] {
        let cli = crate::args::Cli::try_parse_from([
            "firemage",
            "vm",
            "attach",
            "web",
            "--interrupt",
            mode,
            "--detach-keys",
            keys,
        ])
        .unwrap();
        let crate::args::Command::Resource(crate::args::Resource::Vm(crate::vm::Command::Attach(
            args,
        ))) = cli.command
        else {
            panic!("expected vm attach");
        };
        assert_eq!(args.plan().is_ok(), valid);
        if valid {
            assert_eq!(
                args.plan().unwrap().interrupt == InterruptMode::Forward,
                mode == "forward"
            );
        }
    }
}

#[test]
fn typed_interrupt_detaches_and_escape_forwards_across_every_read_split() {
    for input in [
        b"abc\x03discard".as_slice(),
        b"abc\x10\x03def",
        b"\x10\x10\x03",
    ] {
        for split in 0..=input.len() {
            let mut matcher = DetachMatcher::new(
                DetachKeys::parse("ctrl-p,ctrl-q").unwrap(),
                InterruptMode::Detach,
            );
            let (mut bytes, mut detached) = matcher.feed(&input[..split]);
            if !detached {
                let (rest, end) = matcher.feed(&input[split..]);
                bytes.extend(rest);
                detached = end;
            }
            let (expected, expected_detach) = if input == b"abc\x03discard" {
                (b"abc".as_slice(), true)
            } else if input == b"abc\x10\x03def" {
                (b"abc\x03def".as_slice(), false)
            } else {
                (b"\x10\x03".as_slice(), false)
            };
            assert_eq!(
                (bytes.as_slice(), detached),
                (expected, expected_detach),
                "split {split}"
            );
            assert!(!matcher.is_holding());
        }
    }
}

#[test]
fn interrupt_escape_timeout_custom_keys_and_disabled_keys() {
    let mut matcher = DetachMatcher::new(None, InterruptMode::Detach);
    assert_eq!(matcher.feed(b"\x10"), (vec![], false));
    assert_eq!(matcher.flush(), b"\x10");
    assert_eq!(matcher.feed(b"\x03remaining"), (vec![], true));
    assert_eq!(matcher.feed(b"\x10\x03"), (vec![3], false));
    let mut matcher = DetachMatcher::new(
        DetachKeys::parse("a,ctrl-p,q").unwrap(),
        InterruptMode::Detach,
    );
    assert_eq!(matcher.feed(b"a\x10\x03"), (b"a\x03".to_vec(), false));
    assert_eq!(matcher.feed(b"a\x10qdiscard"), (vec![], true));
    let mut matcher = DetachMatcher::new(
        DetachKeys::parse("ctrl-p,ctrl-q").unwrap(),
        InterruptMode::Forward,
    );
    assert_eq!(
        matcher.feed(b"\x03\x10\x03"),
        (b"\x03\x10\x03".to_vec(), false)
    );
    assert_eq!(matcher.feed(b"\x10\x11"), (vec![], true));
}

#[test]
fn detach_hints_show_reattach_and_the_correct_explicit_stop_command() {
    let requested = Outcome::Detached(DetachReason::Requested);
    assert_eq!(
        report(&requested, "web", &work()),
        "[detached from work]\nreattach with `firemage vm shell web --session work`"
    );
    let named = attach_hint("web", &work(), InterruptMode::Detach);
    assert!(named.contains("Ctrl+C detaches; ctrl-p,ctrl-c sends Ctrl+C"));
    assert!(named.contains("firemage vm session kill web work"));
    let main = attach_hint(
        "web",
        &Label::Main { is_job: false },
        InterruptMode::Forward,
    );
    assert!(main.contains("Ctrl+C goes to the program"));
    assert!(main.contains("firemage vm stop web"));
    assert!(!main.contains("session kill"));
    let unsafe_name = Label::Named("bad\x1b[0m".into());
    assert!(
        !attach_hint("web\x07", &unsafe_name, InterruptMode::Detach).contains(['\x1b', '\x07'])
    );
    assert_eq!(Outcome::Signal(libc::SIGINT).exit_code(), 130);
}
