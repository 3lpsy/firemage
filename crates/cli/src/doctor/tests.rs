use crate::args::{Cli, Command, DirectCommand};
use clap::Parser;
use firemage_doctor::{Check, DoctorReport, SourceView, Summary};

#[test]
fn doctor_takes_serve_flags_and_direct_keeps_check_as_an_alias() {
    let cli = Cli::try_parse_from([
        "firemage",
        "-c",
        "/etc/firemage/config.toml",
        "doctor",
        "--json",
        "--strict",
        "--listen",
        "127.0.0.1:9000",
    ])
    .unwrap();
    let Command::Doctor(doctor) = cli.command else {
        panic!("doctor")
    };
    assert!(doctor.flags.json && doctor.flags.strict);
    assert_eq!(doctor.server.listen.as_deref(), Some("127.0.0.1:9000"));
    for verb in ["doctor", "check"] {
        let cli =
            Cli::try_parse_from(["firemage", "direct", "-d", "/srv/fm", verb, "--strict"]).unwrap();
        let Command::Direct(direct) = cli.command else {
            panic!("direct")
        };
        let DirectCommand::Doctor(flags) = direct.command else {
            panic!("{verb}")
        };
        assert!(flags.strict && !flags.json);
    }
}

#[test]
fn the_table_shows_fixes_under_findings_and_a_summary() {
    let report = DoctorReport {
        version: "0.22.0",
        source: SourceView {
            kind: "server",
            config: "/etc/firemage/config.toml".into(),
        },
        data_dir: "/data/firemage".into(),
        root: true,
        summary: Summary {
            ok: 1,
            warn: 0,
            fail: 1,
            skip: 0,
        },
        checks: vec![
            Check::ok("kvm", "/dev/kvm is readable and writable"),
            Check::fail("cgroup-controllers", "pids missing").with_fix("enable pids"),
        ],
    };
    let expected = "\
Firemage 0.22.0 doctor (server /etc/firemage/config.toml, data /data/firemage, root)
STATUS  CHECK               GROUP     DETAIL
ok      kvm                 host      /dev/kvm is readable and writable
FAIL    cgroup-controllers  host      pids missing
                                      fix: enable pids
1 ok, 0 warnings, 1 failure, 0 skipped
";
    assert_eq!(super::render::table(&report), expected);
    assert!(report.is_failing(false));
}
