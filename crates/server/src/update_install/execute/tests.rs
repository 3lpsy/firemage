#![allow(unsafe_code)]
use super::*;
use crate::update_install::target::Target;
use std::{
    fs::File,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::PathBuf,
};

const FIXTURE: &str = "FIREMAGE_TEST_UPDATE_DIRECTORY";
const CHILD: &str = "update_install::execute::tests::update_reexec_child";

#[tokio::test]
#[ignore = "requires a writable directory without shared-writable ancestors"]
async fn update_reexec_retains_data_lock_argv_environment_and_completion_journal() {
    run_fixture(false).await;
}

#[tokio::test]
#[ignore = "requires a writable directory without shared-writable ancestors"]
async fn update_failed_exec_restores_original_without_touching_schema() {
    run_fixture(true).await;
}

// The updater refuses shared writable ancestors, so fixtures take the first protected base: the
// temporary directory, the test's own build directory or the home directory.
fn fixture_directory() -> tempfile::TempDir {
    let uid = unsafe { libc::geteuid() };
    let build = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from));
    [
        Some(std::env::temp_dir()),
        build,
        std::env::var_os("HOME").map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .filter_map(|path| std::fs::canonicalize(path).ok())
    .filter(|path| {
        path.ancestors().all(|ancestor| {
            std::fs::symlink_metadata(ancestor).is_ok_and(|metadata| {
                metadata.is_dir()
                    && metadata.mode() & 0o022 == 0
                    && (metadata.uid() == 0 || metadata.uid() == uid)
            })
        })
    })
    .find_map(|path| tempfile::tempdir_in(path).ok())
    .expect("updater fixtures need a writable protected temporary, build or home directory")
}

async fn run_fixture(fail_exec: bool) {
    let directory = fixture_directory();
    let executable = directory.path().join("firemage");
    std::fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o750)).unwrap();
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        tokio::process::Command::new(&executable)
            .args(["--exact", CHILD, "--nocapture"])
            .env(FIXTURE, directory.path())
            .env(
                "FIREMAGE_TEST_UPDATE_FAIL_EXEC",
                if fail_exec { "1" } else { "0" },
            )
            .env(
                "FIREMAGE_UPDATE_LOCK_FD",
                "stale-value-from-previous-update",
            )
            .env(
                "FIREMAGE_TEST_UPDATE_BYTES",
                std::ffi::OsString::from_vec(vec![0x66, 0xff]),
            )
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let journal = UpdateJournal::read(&directory.path().join("data"))
        .unwrap()
        .unwrap();
    assert_eq!(
        journal.phase,
        if fail_exec {
            UpdatePhase::Failed
        } else {
            UpdatePhase::Complete
        }
    );
    if !fail_exec {
        assert!(journal.previous.is_file());
    }
    assert!(journal.backup.is_file());
    assert_eq!(
        std::fs::read(directory.path().join("verified")).unwrap(),
        b"reexec verified"
    );
    assert_eq!(
        std::fs::metadata(executable).unwrap().permissions().mode() & 0o777,
        0o750
    );
}

#[tokio::test]
async fn update_reexec_child() {
    let Some(directory) = std::env::var_os(FIXTURE).map(PathBuf::from) else {
        return;
    };
    let config = firemage_config::Server {
        data_dir: Some(directory.join("data")),
        asset_dir: Some(directory.join("assets")),
        kernel_dir: Some(directory.join("kernels")),
        ..Default::default()
    };
    if UpdateJournal::read(&config.data_dir()).unwrap().is_some() {
        assert_eq!(
            std::env::var_os("FIREMAGE_TEST_UPDATE_BYTES")
                .unwrap()
                .into_vec(),
            vec![0x66, 0xff]
        );
        assert_eq!(
            UpdateJournal::read(&config.data_dir())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Replaced
        );
        let engine = Engine::open(config).await.unwrap();
        let competing = File::options()
            .read(true)
            .write(true)
            .open(engine.config().data_dir().join("server.lock"))
            .unwrap();
        assert!(
            competing.try_lock().is_err(),
            "inherited engine lock must exclude another open-file description"
        );
        assert_eq!(
            UpdateJournal::read(&engine.config().data_dir())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Migrating
        );
        UpdateJournal::mark_ready(&engine.config().data_dir()).unwrap();
        std::fs::write(directory.join("verified"), b"reexec verified").unwrap();
        return;
    }
    let engine = Engine::open(config).await.unwrap();
    let freeze = engine.runtime.freeze_for_update().await.unwrap();
    let target = Target::current().unwrap();
    let backup = engine.config().data_dir().join("backup.sqlite");
    firemage_queries::backup_before_outbound_migration(&engine.config().database(), &backup)
        .await
        .unwrap();
    let journal = UpdateJournal {
        staged: None,
        version: env!("CARGO_PKG_VERSION").into(),
        executable: target.path.clone(),
        previous: target.previous().unwrap(),
        backup,
        phase: UpdatePhase::Prepared,
        message: "fixture prepared".into(),
    };
    journal.save(&engine.config().data_dir()).unwrap();
    let mut staged = target.stage().unwrap();
    let fail_exec = std::env::var("FIREMAGE_TEST_UPDATE_FAIL_EXEC").is_ok_and(|value| value == "1");
    if fail_exec {
        use std::io::Write;
        staged.write_all(b"invalid executable").unwrap();
    } else {
        std::io::copy(&mut File::open(&target.path).unwrap(), staged.as_file_mut()).unwrap();
    }
    let install = Install {
        _freeze: freeze,
        target,
        staged: staged.into_temp_path(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    if fail_exec {
        assert!(install.replace_and_restart(&engine, journal).await.is_err());
        let mut magic = [0; 4];
        std::io::Read::read_exact(&mut File::open(&install.target.path).unwrap(), &mut magic)
            .unwrap();
        assert_eq!(&magic, b"\x7fELF");
        assert_eq!(
            UpdateJournal::read(&engine.config().data_dir())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Failed
        );
        std::fs::write(directory.join("verified"), b"reexec verified").unwrap();
        return;
    }
    install.replace_and_restart(&engine, journal).await.unwrap();
    panic!("successful reexec cannot return");
}
