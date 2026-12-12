use crate::Check;
use firemage_config::{Config, Server};
use serde::Serialize;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Where doctor reads its settings. `flags` are the parsed server flags and `FIREMAGE_*`
/// variables, merged over the file exactly as `serve` or `direct` merge them.
pub enum Source {
    /// `-c PATH` when `explicit`, otherwise the default client path.
    Server {
        path: PathBuf,
        explicit: bool,
        flags: Box<Server>,
    },
    /// `direct -d DIR`; the directory comes from the flags.
    Direct { flags: Box<Server> },
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceView {
    /// `server` or `direct`.
    pub kind: &'static str,
    pub config: PathBuf,
}

pub(crate) struct Loaded {
    pub config: Server,
    pub view: SourceView,
    /// The `config` and `config-file` rows.
    pub rows: Vec<Check>,
}

impl Source {
    /// Never fails: an unreadable or invalid file becomes a failing `config` row and the
    /// remaining checks run on the flags alone.
    pub(crate) fn load(self) -> Loaded {
        match self {
            Self::Server {
                path,
                explicit,
                flags,
            } => server(path, explicit, *flags),
            Self::Direct { flags } => direct(*flags),
        }
    }
}

fn server(path: PathBuf, explicit: bool, flags: Server) -> Loaded {
    let (file, failure) = match read(&path) {
        Ok(Some(file)) => (file, None),
        Ok(None) if !explicit => (Config::default(), None),
        Ok(None) => (
            Config::default(),
            Some(format!("{} does not exist", path.display())),
        ),
        Err(error) => (Config::default(), Some(error)),
    };
    let mut config = flags.merge(file.server);
    // Like `Engine::open`, but a relative directory stays relative so data-dir can warn.
    if config.data_dir().is_absolute()
        && let Ok(canonical) = std::fs::canonicalize(config.data_dir())
    {
        config.data_dir = Some(canonical);
    }
    let row = config_row(&config, failure, &path);
    Loaded {
        rows: vec![row, config_file(&path)],
        view: SourceView {
            kind: "server",
            config: path,
        },
        config,
    }
}

fn direct(flags: Server) -> Loaded {
    let dir = flags
        .data_dir
        .clone()
        .map(|dir| std::path::absolute(&dir).unwrap_or(dir))
        .map(|dir| std::fs::canonicalize(&dir).unwrap_or(dir));
    let path = dir
        .as_deref()
        .unwrap_or(Path::new("."))
        .join("firemage.toml");
    let (file, failure) = match dir.as_ref().map(|dir| (dir, read(&path))) {
        None => (
            Config::default(),
            Some("direct mode needs a data directory: -d DIR or FIREMAGE_DATA_DIR".into()),
        ),
        Some((_, Ok(Some(file)))) => (file, None),
        Some((dir, Ok(None))) => (
            Config::default(),
            Some(format!(
                "{} is not a direct data directory; run `firemage direct -d {} init` first",
                dir.display(),
                dir.display()
            )),
        ),
        Some((_, Err(error))) => (Config::default(), Some(error)),
    };
    let config = flags.merge(file.server);
    let config = match &dir {
        Some(dir) => config.pinned_to(dir),
        None => config,
    };
    let row = config_row(&config, failure, &path);
    Loaded {
        rows: vec![
            row,
            Check::skip("config-file", "direct mode; data-dir covers firemage.toml"),
        ],
        view: SourceView {
            kind: "direct",
            config: path,
        },
        config,
    }
}

/// The parsed file, `None` when it does not exist, or a message without file contents.
fn read(path: &Path) -> Result<Option<Config>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(format!("{}: {error}; run doctor as root", path.display()));
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    toml::from_str(&text).map(Some).map_err(|error| {
        format!(
            "{}: {}",
            path.display(),
            firemage_redact::toml_error(&error, &text)
        )
    })
}

fn config_row(config: &Server, failure: Option<String>, path: &Path) -> Check {
    const FIX: &str = "correct the configuration; see docs/CONFIG.md";
    if let Some(failure) = failure {
        return Check::fail("config", failure).with_fix(FIX);
    }
    match config.validate() {
        Ok(()) if path.exists() => Check::ok("config", format!("{} is valid", path.display())),
        Ok(()) => Check::ok(
            "config",
            format!(
                "no file at {}; flags and environment are valid",
                path.display()
            ),
        ),
        Err(error) => Check::fail("config", format!("{error:#}")).with_fix(FIX),
    }
}

/// The server file may hold secrets: warn unless it is a root-owned private regular file
/// under protected directories.
fn config_file(path: &Path) -> Check {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Check::skip("config-file", format!("no file at {}", path.display()));
        }
        Err(error) => return Check::warn("config-file", format!("{}: {error}", path.display())),
    };
    let mut problems = Vec::new();
    if metadata.file_type().is_symlink() {
        problems.push("a symlink".to_owned());
    } else {
        if metadata.uid() != 0 {
            problems.push(format!("owned by uid {}", metadata.uid()));
        }
        if metadata.mode() & 0o077 != 0 {
            problems.push(format!(
                "mode {:04o} lets other users read or change it",
                metadata.mode() & 0o7777
            ));
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if let Err(error) = firemage_runtime_host_checks::ensure_trusted_path(parent) {
        problems.push(error.to_string());
    }
    if problems.is_empty() {
        Check::ok(
            "config-file",
            format!("{} is root-owned and private", path.display()),
        )
    } else {
        Check::warn("config-file", format!("{}: {}", path.display(), problems.join("; ")))
            .with_fix("chown root:root FILE && chmod 600 FILE; every parent must be root-owned and not group/world writable")
    }
}
