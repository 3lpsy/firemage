use super::token::{Class, Line, Spans};
use super::{json, shell, toml, yaml};

/// Paint layers stop above this size; the textarea alone shows larger text.
pub const PAINT_MAX_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Syntax {
    #[default]
    Plain,
    Shell,
    Toml,
    Json,
    Yaml,
}
impl Syntax {
    /// Choices in the order a syntax select lists them.
    pub const ALL: [Self; 5] = [Self::Shell, Self::Toml, Self::Json, Self::Yaml, Self::Plain];
    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "Plain text",
            Self::Shell => "Shell",
            Self::Toml => "TOML",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
        }
    }
    /// Stable value for a select option.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Shell => "shell",
            Self::Toml => "toml",
            Self::Json => "json",
            Self::Yaml => "yaml",
        }
    }
    pub fn from_slug(slug: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|syntax| syntax.slug() == slug)
            .unwrap_or_default()
    }
    /// The file extension decides, then a shell shebang, else plain text.
    pub fn detect(filename: &str, content: &str) -> Self {
        let extension = filename
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase());
        match extension.as_deref() {
            Some("sh" | "bash" | "zsh" | "ksh") => return Self::Shell,
            Some("toml") => return Self::Toml,
            Some("json") => return Self::Json,
            Some("yaml" | "yml") => return Self::Yaml,
            _ => {}
        }
        let shebang = content.lines().next().unwrap_or_default();
        let interpreter = shebang
            .strip_prefix("#!")
            .and_then(|command| {
                command
                    .split_whitespace()
                    .find(|word| *word != "/usr/bin/env")
            })
            .and_then(|program| program.rsplit('/').next());
        if matches!(
            interpreter,
            Some("sh" | "bash" | "dash" | "ash" | "zsh" | "ksh")
        ) {
            Self::Shell
        } else {
            Self::Plain
        }
    }
    /// Every line of `source` with its tokens; each line starts in the state the previous left.
    pub fn highlight(self, source: &str) -> Vec<Line> {
        match self {
            Self::Plain => lines(source, |text, _: &mut (), spans| {
                spans.push(text.len(), Class::Plain)
            }),
            Self::Shell => lines(source, shell::line),
            Self::Toml => lines(source, toml::line),
            Self::Json => lines(source, json::line),
            Self::Yaml => lines(source, yaml::line),
        }
    }
}

/// False for extensions that are never text (archives, disk images, media, binaries). Pages use it
/// to offer text views; the server still decides what is editable.
pub fn is_likely_text(filename: &str) -> bool {
    const BINARY: &[&str] = &[
        "gz", "tgz", "tar", "zip", "xz", "zst", "bz2", "7z", "img", "iso", "ext4", "qcow2", "raw",
        "bin", "so", "a", "o", "elf", "exe", "dll", "wasm", "deb", "rpm", "apk", "jar", "class",
        "pyc", "png", "jpg", "jpeg", "gif", "webp", "ico", "pdf", "woff", "woff2", "ttf", "otf",
        "mp3", "mp4", "sqlite", "db", "der", "p12", "pfx", "fmsnap",
    ];
    filename
        .rsplit_once('.')
        .is_none_or(|(_, extension)| !BINARY.contains(&extension.to_ascii_lowercase().as_str()))
}

fn lines<S: Default>(source: &str, tokenize: impl Fn(&str, &mut S, &mut Spans)) -> Vec<Line> {
    let mut state = S::default();
    source
        .split('\n')
        .map(|text| {
            let mut spans = Spans::default();
            tokenize(text, &mut state, &mut spans);
            Line::new(text, spans)
        })
        .collect()
}

#[cfg(test)]
#[path = "../tests/language_tests.rs"]
mod tests;
