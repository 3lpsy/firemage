use firemage_mount_types::{RelativePath, ScanIssue, ScanIssueCode};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Default)]
pub(crate) struct ScanState {
    pub paths: BTreeMap<RelativePath, libc::stat>,
    pub skipped: BTreeSet<RelativePath>,
    pub deferred: BTreeSet<RelativePath>,
    pub retained: BTreeSet<RelativePath>,
    pub issues: Vec<ScanIssue>,
    pub is_changed: bool,
    pub work: firemage_mount_sync::ObservedWork,
}

impl ScanState {
    pub fn protect(
        &mut self,
        path: RelativePath,
        code: ScanIssueCode,
        message: impl std::fmt::Display,
    ) {
        self.skipped.insert(path.clone());
        if matches!(
            code,
            ScanIssueCode::Changed | ScanIssueCode::PermissionDenied
        ) {
            self.deferred.insert(path.clone());
        }
        self.is_changed |= code == ScanIssueCode::Changed;
        if self.issues.len() < 64 {
            let message: String = message
                .to_string()
                .as_bytes()
                .escape_ascii()
                .take(512)
                .map(char::from)
                .collect();
            self.issues.push(ScanIssue {
                path,
                code,
                message,
            });
        }
    }
    pub fn defer(&mut self, path: &RelativePath, error: io::Error) -> io::Result<()> {
        let code = if firemage_mount_sync::is_changed(&error) {
            ScanIssueCode::Changed
        } else {
            match error.kind() {
                io::ErrorKind::PermissionDenied => ScanIssueCode::PermissionDenied,
                io::ErrorKind::FileTooLarge => ScanIssueCode::FileTooLarge,
                io::ErrorKind::Unsupported => ScanIssueCode::Unavailable,
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => ScanIssueCode::Changed,
                _ if matches!(
                    error.raw_os_error(),
                    Some(libc::ELOOP | libc::EXDEV | libc::ENAMETOOLONG)
                ) =>
                {
                    ScanIssueCode::Unavailable
                }
                _ => return Err(error),
            }
        };
        let message = match code {
            ScanIssueCode::Changed if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
                "File disappeared or changed type during synchronization. It will be checked again automatically.".to_owned(),
            ScanIssueCode::Changed =>
                "File changed during synchronization. It will be retried automatically.".to_owned(),
            ScanIssueCode::PermissionDenied =>
                "Cannot read this path. Check its permissions; synchronization will retry automatically.".to_owned(),
            _ => error.to_string(),
        };
        self.protect(path.clone(), code, message);
        Ok(())
    }
    pub fn is_protected(&self, path: &RelativePath) -> bool {
        is_covered(&self.skipped, path)
    }
    pub fn prune(&mut self) {
        let skipped = &self.skipped;
        self.paths.retain(|path, _| !is_covered(skipped, path));
        self.retained.retain(|path| self.paths.contains_key(path));
    }
}

#[cfg(test)]
#[path = "tests/scan_state_tests.rs"]
mod tests;

fn is_covered(skipped: &BTreeSet<RelativePath>, path: &RelativePath) -> bool {
    if skipped.is_empty() {
        return false;
    }
    let bytes = path.as_bytes();
    skipped.contains(path)
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| *byte == b'/' && skipped.contains(&bytes[..index]))
}
