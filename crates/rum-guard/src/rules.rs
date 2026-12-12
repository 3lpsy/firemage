//! Line rules that refuse any build input able to compile RUM in, turn it on or carry its values.
//! Patterns match case-insensitively, one line at a time, like `git grep -iE`.
use regex::Regex;

pub const WORD: &str = r"(^|[^a-z])rum([^a-z]|$)";
pub const COMPILED_IN: &str =
    r#"env![[:space:]]*\([[:space:]]*"([^"]*[^a-z"])?rum([^a-z"][^"]*)?""#;
pub const DOCKER_ARG: &str = r"^[[:space:]]*(arg|env)[[:space:]]+(.*[^a-z])?rum([^a-z]|$)";
pub const CFG_FLAG: &str = r#"--cfg["',[:space:]=]*([a-z0-9_]*_)?rum"#;
pub const FEATURE: &str =
    r"^[[:space:]]*(rum|[a-z0-9_-]*[-_]rum)([-_][a-z0-9_-]*)?[[:space:]]*=[[:space:]]*\[";
// FIREMAGE_RUM and --rum carry a TOML table inline.
pub const ENV_ON: &str = r"(FIREMAGE_RUM|--rum)[^#]*enabled[[:space:]]*=[[:space:]]*true";
pub const ENV_VALUE: &str = r#"(FIREMAGE_RUM|--rum)[^#]*(organization|client_token|site)[[:space:]]*=[[:space:]]*["'][^"']+"#;
// A build or CI file has no reason to set the table at all, and a multi-line value hides its keys
// from the line checks.
pub const ENV_SET: &str = r#"^[^#]*(FIREMAGE_RUM["']?[[:space:]]*[:=]|--rum[[:space:]=])"#;

/// Tracked paths a rule reads, as git pathspec globs select them (`*` also crosses `/`).
#[derive(Clone, Copy)]
pub enum Scope {
    Rust,
    BuildScripts,
    Dockerfiles,
    CfgCarriers,
    Manifests,
    Shipped,
    BuildFiles,
}

impl Scope {
    pub fn is_covering(self, path: &str) -> bool {
        let dockerfile = path.contains("Dockerfile") || path.contains("Containerfile");
        let ci = [".forgejo/", ".github/"]
            .iter()
            .any(|dir| path.starts_with(dir));
        let compose =
            path.contains("compose") && (path.ends_with(".yml") || path.ends_with(".yaml"));
        match self {
            Self::Rust => path.ends_with(".rs"),
            Self::BuildScripts => path.ends_with("build.rs"),
            Self::Dockerfiles => dockerfile,
            Self::CfgCarriers => {
                path == "justfile"
                    || path.ends_with(".sh")
                    || dockerfile
                    || ci
                    || path.starts_with(".cargo/")
            }
            Self::Manifests => path.ends_with("Cargo.toml"),
            Self::Shipped => {
                path == "justfile" || ci || dockerfile || compose || path.contains("example")
            }
            Self::BuildFiles => path == "justfile" || ci || dockerfile || compose,
        }
    }
}

pub struct Rule {
    pub why: &'static str,
    pub scope: Scope,
    pattern: Regex,
}

impl Rule {
    fn new(why: &'static str, scope: Scope, pattern: &str) -> Result<Self, regex::Error> {
        Ok(Self {
            why,
            scope,
            pattern: insensitive(pattern)?,
        })
    }

    pub fn is_refused(&self, line: &str) -> bool {
        self.pattern.is_match(line)
    }
}

pub fn insensitive(pattern: &str) -> Result<Regex, regex::Error> {
    Regex::new(&format!("(?i){pattern}"))
}

pub fn rules() -> Result<Vec<Rule>, regex::Error> {
    use Scope::{BuildFiles, BuildScripts, CfgCarriers, Dockerfiles, Manifests, Rust, Shipped};
    Ok(vec![
        Rule::new("env! or option_env! names a RUM key", Rust, COMPILED_IN)?,
        Rule::new("a build script reads RUM", BuildScripts, WORD)?,
        Rule::new("a Dockerfile ARG or ENV names RUM", Dockerfiles, DOCKER_ARG)?,
        Rule::new("a --cfg flag names RUM", CfgCarriers, CFG_FLAG)?,
        Rule::new("a cargo feature names RUM", Manifests, FEATURE)?,
        Rule::new("a shipped file turns RUM on", Shipped, ENV_ON)?,
        Rule::new("a shipped file carries a RUM value", Shipped, ENV_VALUE)?,
        Rule::new("a build or CI file sets FIREMAGE_RUM", BuildFiles, ENV_SET)?,
    ])
}

/// Lines as a rule reads them; a Dockerfile's continuation lines join first, so a variable on a
/// later line of one ARG or ENV is still seen.
pub fn lines(scope: Scope, text: &str) -> Vec<String> {
    if !matches!(scope, Scope::Dockerfiles) {
        return text.lines().map(str::to_owned).collect();
    }
    let mut joined = Vec::new();
    let mut pending = String::new();
    for line in text.lines() {
        if let Some(start) = line.trim_end().strip_suffix('\\') {
            pending.push_str(start);
            pending.push(' ');
        } else {
            joined.push(std::mem::take(&mut pending) + line);
        }
    }
    if !pending.is_empty() {
        joined.push(pending);
    }
    joined
}
