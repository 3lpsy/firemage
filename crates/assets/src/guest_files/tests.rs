use firemage_wire::GuestFileKind;

#[test]
fn directory_preserves_spaces_unicode_and_handles_control_names_without_commands() {
    let output = "/2/040755/0/0/.//\n/2/040755/0/0/..//\n/12/100640/1000/1001/report final.json/21/\n/13/040750/0/0/資料//\n/14/120777/0/0/link/10/\n/15/010600/0/0/fifo/0/\n/16/100600/-1/-1/a\nb/2/\n\n";
    let entries = super::parse::directory(output.as_bytes()).unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(entries[0].name, "資料");
    assert_eq!(entries[0].kind, GuestFileKind::Directory);
    assert_eq!(entries[0].size_bytes, None);
    let report = entries.iter().find(|file| file.inode == 12).unwrap();
    assert_eq!(report.name, "report final.json");
    assert_eq!(report.mode, 0o640);
    assert_eq!(report.uid, 1000);
    assert_eq!(report.gid, 1001);
    assert_eq!(report.size_bytes, Some(21));
    assert_eq!(
        entries.iter().find(|f| f.inode == 14).unwrap().kind,
        GuestFileKind::Symlink
    );
    assert_eq!(
        entries.iter().find(|f| f.inode == 15).unwrap().kind,
        GuestFileKind::Special
    );
    let control = entries.iter().find(|f| f.inode == 16).unwrap();
    assert_eq!(control.name, "a\\nb");
    assert_eq!(control.uid, u32::MAX);
    for bad in [
        "junk",
        "/12/100600/0/0/a/1",
        "/12/100600/0/0/a/1/extra\n",
        "/x/100600/0/0/a/1/\n",
    ] {
        assert!(super::parse::directory(bad.as_bytes()).is_err(), "{bad}");
    }
    assert!(super::parse::directory("/12/100600/0/0/a/1/\n".repeat(4097).as_bytes()).is_err());
}

#[test]
fn inode_type_rejects_symlinks_special_files_and_mismatched_inode() {
    let stat = b"Inode: 12   Type: regular    Mode:  0644   Flags: 0x80000\nGeneration: 0\n";
    super::parse::ensure_type(stat, 12, "regular").unwrap();
    assert!(super::parse::ensure_type(stat, 13, "regular").is_err());
    assert!(super::parse::ensure_type(stat, 12, "directory").is_err());
    for kind in ["symlink", "character special", "FIFO", "socket", "bad type"] {
        assert!(
            super::parse::ensure_type(
                format!("Inode: 12 Type: {kind} Mode: 0777").as_bytes(),
                12,
                "regular"
            )
            .is_err()
        );
    }
    assert!(firemage_wire::ensure_guest_inode(0).is_err());
    assert!(firemage_wire::ensure_guest_inode(1).is_err());
}

#[tokio::test]
async fn reader_preserves_binary_and_rejects_overflow_and_parser_diagnostics() {
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args([
        "-c",
        "printf '\\000\\377hello'; printf 'debugfs 1.47.0\\n' >&2",
    ]);
    let mut output = Vec::new();
    assert_eq!(
        super::process::run(&mut command, &mut output, 7, super::process::READ_BUDGET)
            .await
            .unwrap(),
        7
    );
    assert_eq!(output, b"\0\xffhello");
    for (script, limit) in [
        ("printf 12345", 4),
        ("printf 'File not found\\n' >&2", 100),
        ("exit 1", 100),
    ] {
        let mut command = tokio::process::Command::new("/bin/sh");
        command.args(["-c", script]);
        assert!(
            super::process::run(
                &mut command,
                &mut Vec::new(),
                limit,
                super::process::READ_BUDGET
            )
            .await
            .is_err()
        );
    }
}

#[tokio::test]
async fn reader_timeout_keeps_collected_diagnostics() {
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args(["-c", "printf 'stalled here\\n' >&2; sleep 30"]);
    let error = super::process::run(
        &mut command,
        &mut Vec::new(),
        100,
        std::time::Duration::from_secs(2),
    )
    .await
    .unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("timed out") && text.contains("stalled here"),
        "{text}"
    );
}

#[tokio::test]
async fn reader_failures_name_the_diagnostic_in_the_top_message() {
    let run = |script: &str| {
        let mut command = tokio::process::Command::new("/bin/sh");
        command.args(["-c", script]);
        async move {
            let error = super::process::run(
                &mut command,
                &mut Vec::new(),
                100,
                super::process::READ_BUDGET,
            )
            .await
            .unwrap_err();
            super::process::failed(error, "debugfs stat <2>")
        }
    };
    // debugfs exits 0 after a disk error: the guest's disk, reported as such with its reason.
    let error = run(
        "printf 'debugfs 1.47.4\\nrootfs: Bad magic number in super-block\\n\\033[2Jstat: Filesystem not open\\n' >&2",
    )
    .await;
    assert_eq!(
        error.to_string(),
        "debugfs stat <2>: guest filesystem read failed: rootfs: Bad magic number in super-block; \\u{1b}[2Jstat: Filesystem not open"
    );
    assert_eq!(
        firemage_errors::Expected::kind_of(&error),
        Some(firemage_errors::Kind::Upstream)
    );
    // A reader that dies is the host's failure: no anticipated kind, but its status is named.
    let error = run("printf 'bwrap: setting up uid map: Permission denied\\n' >&2; exit 1").await;
    assert_eq!(
        error.to_string(),
        "debugfs stat <2>: guest filesystem reader exit status: 1: bwrap: setting up uid map: Permission denied"
    );
    assert_eq!(firemage_errors::Expected::kind_of(&error), None);
    let long = run("head -c 4000 /dev/zero | tr '\\0' x >&2")
        .await
        .to_string();
    assert!(long.len() < 600, "{long}");
}
