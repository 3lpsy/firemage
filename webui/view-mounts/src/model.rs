use firemage_mount_types::{
    ConflictPolicy, Limits, MountDefinition, MountSource, Permissions, S3Backend,
};
use serde_json::Value;

pub fn source_label(source: &Value) -> String {
    match source["kind"].as_str().unwrap_or_default() {
        "local" => source["path"].as_str().unwrap_or_default().into(),
        "remote" => format!(
            "CLI directory · {}",
            source["endpoint_id"].as_str().unwrap_or_default()
        ),
        "s3" => format!(
            "{} · {}/{}",
            if source["backend"] == "aws" {
                "AWS S3"
            } else {
                "Garage"
            },
            source["bucket"].as_str().unwrap_or_default(),
            source["prefix"].as_str().unwrap_or_default()
        ),
        _ => "Unknown source".into(),
    }
}
#[derive(Clone, PartialEq)]
pub struct MountForm {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub endpoint_id: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub provider: String,
    pub connection: Option<firemage_wire::OutboundConnection>,
    legacy_proxy: Option<String>,
    pub conflict: String,
    pub includes: String,
    pub ignores: String,
    pub uid: String,
    pub gid: String,
    pub file_mode: String,
    pub directory_mode: String,
    pub xattrs: String,
    pub limits: Vec<String>,
    pub baseline_revisions: u64,
}
pub const LIMIT_FIELDS: [&str; 6] = [
    "Maximum entries",
    "Maximum file bytes",
    "Maximum total bytes",
    "Maximum frame bytes",
    "Maximum streams",
    "Transfer bytes per second",
];
impl MountForm {
    pub fn new(value: &Value) -> Self {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        let source = &value["source"];
        let st = |key: &str| source[key].as_str().unwrap_or_default().to_owned();
        let limits = serde_json::from_value::<Limits>(value["limits"].clone()).unwrap_or_default();
        let permissions =
            serde_json::from_value::<Permissions>(value["permissions"].clone()).unwrap_or_default();
        Self {
            name: text("name"),
            kind: match st("kind").as_str() {
                "s3" => st("backend"),
                "remote" => "remote".into(),
                _ => "local".into(),
            },
            path: st("path"),
            endpoint_id: st("endpoint_id"),
            endpoint: st("endpoint"),
            region: st("region"),
            bucket: st("bucket"),
            prefix: st("prefix"),
            provider: st("credential_provider"),
            legacy_proxy: optional(&st("upstream_proxy")),
            connection: if source["connection"].is_object() || value["id"].is_string() {
                serde_json::from_value(source["connection"].clone()).ok()
            } else {
                Some(firemage_wire::OutboundConnection::direct())
            },
            conflict: if value["conflict_policy"] == "vm-wins" {
                "vm-wins"
            } else {
                "host-wins"
            }
            .into(),
            includes: if value.get("include").is_some() {
                lines(&value["include"])
            } else {
                firemage_mount_types::default_include_patterns().join("\n")
            },
            ignores: if value.get("ignore").is_some() {
                lines(&value["ignore"])
            } else {
                firemage_mount_types::default_ignore_patterns().join("\n")
            },
            uid: permissions.uid.map(|v| v.to_string()).unwrap_or_default(),
            gid: permissions.gid.map(|v| v.to_string()).unwrap_or_default(),
            file_mode: format!("{:04o}", permissions.file_mode),
            directory_mode: format!("{:04o}", permissions.directory_mode),
            xattrs: permissions.xattrs.join("\n"),
            limits: limit_strings(&limits),
            baseline_revisions: limits.max_baseline_revisions,
        }
    }
    /// The validated definition; `previous` is the stored name an edit may keep.
    pub fn definition(&self, previous: Option<&str>) -> Result<MountDefinition, String> {
        firemage_wire::ensure_alias_change("mount name", &self.name, previous)
            .map_err(|e| e.to_string())?;
        let source = match self.kind.as_str() {
            "local" => MountSource::Local {
                path: self.path.clone(),
            },
            "remote" => MountSource::Remote {
                endpoint_id: self.endpoint_id.clone(),
            },
            "aws" | "garage" => MountSource::S3 {
                connection: self.connection.clone(),
                backend: if self.kind == "aws" {
                    S3Backend::Aws
                } else {
                    S3Backend::Garage
                },
                endpoint: self.endpoint.clone(),
                region: self.region.clone(),
                bucket: self.bucket.clone(),
                prefix: self.prefix.clone(),
                credential_provider: self.provider.clone(),
                upstream_proxy: if self.connection.is_none() {
                    self.legacy_proxy.clone()
                } else {
                    None
                },
            },
            _ => return Err("Choose a source type".into()),
        };
        let n: Vec<u64> = self
            .limits
            .iter()
            .zip(LIMIT_FIELDS)
            .map(|(v, label)| {
                v.parse()
                    .map_err(|_| format!("{label} must be a whole number"))
            })
            .collect::<Result<_, _>>()?;
        let size = |i: usize| {
            usize::try_from(n[i]).map_err(|_| format!("{} is too large", LIMIT_FIELDS[i]))
        };
        let definition = MountDefinition {
            name: self.name.clone(),
            source,
            include: split_patterns(&self.includes),
            ignore: split_patterns(&self.ignores),
            conflict_policy: if self.conflict == "vm-wins" {
                ConflictPolicy::VmWins
            } else {
                ConflictPolicy::HostWins
            },
            permissions: Permissions {
                uid: parse_id(&self.uid)?,
                gid: parse_id(&self.gid)?,
                file_mode: mode(&self.file_mode)?,
                directory_mode: mode(&self.directory_mode)?,
                xattrs: split_lines(&self.xattrs),
            },
            limits: Limits {
                max_entries: size(0)?,
                max_file_bytes: n[1],
                max_total_bytes: n[2],
                max_frame_bytes: size(3)?,
                max_streams: size(4)?,
                max_bytes_per_second: n[5],
                max_baseline_revisions: self.baseline_revisions,
            },
        };
        definition.ensure_valid()?;
        Ok(definition)
    }
}
/// Limit field values in `LIMIT_FIELDS` order.
pub fn limit_strings(limits: &Limits) -> Vec<String> {
    [
        limits.max_entries as u64,
        limits.max_file_bytes,
        limits.max_total_bytes,
        limits.max_frame_bytes as u64,
        limits.max_streams as u64,
        limits.max_bytes_per_second,
    ]
    .into_iter()
    .map(|v| v.to_string())
    .collect()
}
fn mode(value: &str) -> Result<u32, String> {
    u32::from_str_radix(value.trim_start_matches("0o"), 8)
        .map_err(|_| "Modes must be octal, such as 0644".into())
}
fn parse_id(value: &str) -> Result<Option<u32>, String> {
    optional(value)
        .map(|v| {
            v.parse()
                .map_err(|_| "UID and GID must be whole numbers".into())
        })
        .transpose()
}
fn optional(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}
fn split_lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}
fn split_patterns(value: &str) -> Vec<String> {
    value
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}
fn lines(value: &Value) -> String {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}
