#![allow(unsafe_code)]
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions};
use serde::{Deserialize, Serialize};
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Local,
    Protocol,
    Worker,
    S3,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema: u32,
    pub root: PathBuf,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_fd: Option<i32>,
    #[serde(default)]
    pub batch_timing: bool,
    #[serde(default)]
    pub object_source: Option<crate::object_source::Source>,
    #[serde(default)]
    pub fault: Option<crate::fault::Fault>,
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub conflict_policy: ConflictPolicy,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default = "one")]
    pub attachments: usize,
    #[serde(default = "firemage_mount_types::default_include_patterns")]
    pub include: Vec<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
}
fn one() -> usize {
    1
}

impl Config {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = crate::input::read_file(path, 65536)?;
        let config: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        config.ensure_valid()?;
        Ok(config)
    }
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.batch_timing
            && (!cfg!(feature = "benchmark-faults")
                || !matches!(self.mode, Mode::Local | Mode::Protocol)
                || self.activity_fd.is_none()
                || self.fault.is_some())
        {
            return Err(io::Error::other(
                "batch timing requires an instrumented direct filesystem session, activity channel, and no fault",
            ));
        }
        if self
            .activity_fd
            .is_some_and(|fd| fd < 3 || self.mode == Mode::Worker)
        {
            return Err(io::Error::other(
                "activity channel requires a direct session and fd >= 3",
            ));
        }
        if let Some(fault) = &self.fault {
            fault.ensure_valid(self)?;
        }
        if (self.mode == Mode::S3) != self.object_source.is_some() {
            return Err(io::Error::other(
                "S3 mode requires exactly one object source",
            ));
        }
        if let Some(source) = &self.object_source {
            source.ensure_valid()?;
        }
        self.limits.ensure_valid().map_err(io::Error::other)?;
        self.permissions.ensure_valid().map_err(io::Error::other)?;
        firemage_mount_sync::FilterRules::new(&self.include, &self.ignore)?;
        if self.schema != 1
            || !(1..=8).contains(&self.attachments)
            || self.attachments > self.limits.max_streams
            || !self.root.is_absolute()
            || self.root.canonicalize()? != self.root
        {
            return Err(io::Error::other("invalid benchmark configuration"));
        }
        let root = std::fs::symlink_metadata(&self.root)?;
        if !root.is_dir()
            || root.uid() != unsafe { libc::geteuid() }
            || root.mode() & 0o077 != 0
            || crate::input::read_file(&self.root.join(".firemage-benchmark"), 64)?
                != b"firemage-mount-bench-v1\n"
        {
            return Err(io::Error::other(
                "benchmark requires its own private marked root",
            ));
        }
        for name in std::iter::once("source".to_owned())
            .chain(std::iter::once("state".to_owned()))
            .chain((0..self.attachments).map(|n| format!("guest-{n}")))
        {
            let path = self.root.join(name);
            let metadata = std::fs::symlink_metadata(&path)?;
            if !metadata.is_dir() || metadata.uid() != root.uid() || path.canonicalize()? != path {
                return Err(io::Error::other(
                    "benchmark roots must be disjoint owned directories",
                ));
            }
        }
        Ok(())
    }
    pub fn guest(&self, index: usize) -> io::Result<PathBuf> {
        if index >= self.attachments {
            return Err(io::Error::other("unknown benchmark attachment"));
        }
        Ok(self.root.join(format!("guest-{index}")))
    }
}
