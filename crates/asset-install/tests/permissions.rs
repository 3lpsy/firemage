#![cfg(target_os = "linux")]
mod common;
use common::Fixture;
use firemage_asset_install::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn git_modes_keep_configured_access_classes_in_replace_and_overlay() {
    for directory_mode in [AssetDirectoryMode::Replace, AssetDirectoryMode::Overlay] {
        for (baseline, executable) in [
            (0o600, 0o700),
            (0o640, 0o750),
            (0o604, 0o705),
            (0o620, 0o730),
            (0o602, 0o703),
            (0o610, 0o710),
            (0o601, 0o701),
            (0o700, 0o700),
            (0o666, 0o777),
        ] {
            let fixture = Fixture::new();
            let destination = fixture.guest.path().join("workspace/project");
            fs::create_dir_all(destination.join("nested")).unwrap();
            let extra = destination.join("nested/extra");
            fs::write(&extra, "guest-owned").unwrap();
            fs::set_permissions(&extra, fs::Permissions::from_mode(0o604)).unwrap();
            fixture.archive(
                &[
                    ("nested/run", b"executable", 0o755),
                    ("nested/owner-run", b"owner-executable", 0o700),
                    ("nested/data", b"ordinary", 0o644),
                ],
                &[],
            );
            let mut entry = fixture.entry(AssetInstallKind::Git);
            entry.mode = baseline;
            entry.directory_mode = directory_mode;
            fixture.install(vec![entry]).unwrap();
            for path in ["", "nested", ".git", "nested/run"] {
                assert_eq!(
                    mode(&destination.join(path)),
                    executable,
                    "{directory_mode:?} baseline {baseline:o}, path {path}"
                );
            }
            assert_eq!(
                mode(&destination.join("nested/owner-run")),
                baseline | 0o100
            );
            assert_eq!(mode(&destination.join("nested/data")), baseline);
            assert_eq!(mode(&destination.join(".git/HEAD")), baseline);
            if directory_mode == AssetDirectoryMode::Overlay {
                assert_eq!(fs::read(&extra).unwrap(), b"guest-owned");
                assert_eq!(mode(&extra), 0o604);
            } else {
                assert!(!extra.exists());
            }
        }
    }
}
