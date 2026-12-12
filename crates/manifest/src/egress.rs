//! One reader for egress policy files, shared by manifests and `egress create|update --file`.
use crate::read::{parse_toml_file, read_text};
use crate::{Entry, PolicyEntry, RelPath};
use firemage_errors::ExpectedContext;
use firemage_wire::EgressPolicy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use toml::{Table, Value};

/// The policy's own limit on `upstream_ca_pem`.
const CA_MAX_BYTES: u64 = 65536;

/// An egress entry as written; `lower` turns its file conveniences into the stored policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySource {
    pub alias: String,
    pub policy: Table,
}

impl TryFrom<PolicyEntry> for PolicySource {
    type Error = anyhow::Error;
    fn try_from(entry: PolicyEntry) -> anyhow::Result<Self> {
        Ok(Self {
            alias: entry.alias,
            policy: Table::try_from(&entry.policy)?,
        })
    }
}

impl PolicySource {
    /// The explicit policy: `upstream_ca_pem = { file }` read relative to `dir`, the HTTP
    /// `allowed_ips` default copied into allow rules, `{client}` templates expanded.
    pub fn lower(&self, dir: &Path) -> anyhow::Result<PolicyEntry> {
        let lowered = || -> anyhow::Result<EgressPolicy> {
            let mut policy = self.policy.clone();
            if let Some(Value::Table(http)) = policy.get_mut("http") {
                read_ca(http, dir)?;
                inherit_allowed_ips(http)?;
            }
            let mut policy = EgressPolicy::deserialize(Value::Table(policy))?;
            policy.expand_client_templates()?;
            Ok(policy)
        };
        Ok(PolicyEntry {
            alias: self.alias.clone(),
            policy: lowered().context_invalid(format!("egress {}", self.alias))?,
        })
    }
    /// Whether the CA comes from `{ file }`, which resolves only next to the source file.
    pub fn is_ca_file(&self) -> bool {
        let http = self.policy.get("http");
        matches!(
            http.and_then(|http| http.get("upstream_ca_pem")),
            Some(Value::Table(_))
        )
    }
}

/// A manifest entry, lowered relative to the file that holds it.
pub(crate) fn resolve(base: &Path, entry: &Entry<PolicySource>) -> anyhow::Result<PolicyEntry> {
    match entry {
        Entry::Inline(source) => source.lower(base),
        Entry::File { file } => {
            let path = file.resolve(base)?;
            let source: PolicySource = parse_toml_file(&path, file.as_str())?;
            let dir = path
                .parent()
                .context_invalid("policy file has no directory")?;
            source.lower(dir).context_invalid(file.as_str().to_owned())
        }
    }
}

/// `egress create|update --file`: `${VAR}` from the host environment, the CA file relative
/// to `path`, then the same lowering as a manifest entry.
pub fn read_policy_file(path: &Path) -> anyhow::Result<PolicyEntry> {
    let source: PolicySource = parse_toml_file(path, &path.display().to_string())?;
    let dir = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    source.lower(dir)
}

/// `upstream_ca_pem = { file = "ca.pem" }` becomes that file's PEM text (not interpolated).
fn read_ca(http: &mut Table, dir: &Path) -> anyhow::Result<()> {
    let Some(Value::Table(source)) = http.get("upstream_ca_pem") else {
        return Ok(());
    };
    let file = match source.get("file") {
        Some(Value::String(file)) if source.len() == 1 => RelPath::new(file.clone())?,
        _ => {
            return Err(firemage_errors::invalid!(
                "upstream_ca_pem takes PEM text or {{ file = \"PATH\" }}"
            ));
        }
    };
    let pem = read_text(&file.resolve(dir)?, CA_MAX_BYTES)
        .context_invalid(format!("upstream_ca_pem file {}", file.as_str()))?;
    http.insert("upstream_ca_pem".into(), Value::String(pem));
    Ok(())
}

/// A non-empty `[policy.http] allowed_ips` fills every allow rule without its own key; a
/// wildcard host must set its own. `[]` is the rule default already. Deny rules and tunnels
/// are untouched.
fn inherit_allowed_ips(http: &mut Table) -> anyhow::Result<()> {
    let Some(default) = http.remove("allowed_ips") else {
        return Ok(());
    };
    let Value::Array(list) = &default else {
        return Err(firemage_errors::invalid!(
            "[policy.http] allowed_ips must be a list of CIDRs"
        ));
    };
    if list.is_empty() {
        return Ok(());
    }
    let Some(Value::Array(rules)) = http.get_mut("rules") else {
        return Ok(());
    };
    for (index, rule) in rules.iter_mut().enumerate() {
        // A malformed rule is left for the typed parse to report.
        let Value::Table(rule) = rule else { continue };
        let is_deny = rule.get("action").and_then(Value::as_str) == Some("deny");
        if is_deny || rule.contains_key("allowed_ips") {
            continue;
        }
        let host = rule.get("host").and_then(Value::as_str).unwrap_or_default();
        firemage_errors::ensure_valid!(
            !host.contains('*'),
            "rule {}: wildcard hosts need their own allowed_ips when [policy.http] allowed_ips is not empty",
            index + 1
        );
        rule.insert("allowed_ips".into(), default.clone());
    }
    Ok(())
}
