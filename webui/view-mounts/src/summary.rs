use crate::model::{MountForm, limit_strings};
use firemage_mount_types::Limits;

/// Source select values and labels, in menu order.
pub const SOURCE_KINDS: [(&str, &str); 4] = [
    ("local", "Server directory"),
    ("remote", "CLI directory"),
    ("aws", "AWS S3"),
    ("garage", "Garage"),
];

/// Collapsed section summaries for the create/edit page.
impl MountForm {
    /// "Garage · datasets/project/", "Server directory · /srv/data".
    pub fn source_summary(&self) -> String {
        let label = SOURCE_KINDS
            .iter()
            .find(|(kind, _)| *kind == self.kind)
            .map_or("Unknown source", |(_, label)| *label);
        let detail = match self.kind.as_str() {
            "local" => self.path.clone(),
            "remote" => self.endpoint_id.clone(),
            _ if self.bucket.is_empty() => String::new(),
            _ => format!("{}/{}", self.bucket, self.prefix),
        };
        if detail.is_empty() {
            label.into()
        } else {
            format!("{label} · {detail}")
        }
    }

    /// Summarize conflict policy and both path filters without expanding the lists.
    pub fn synchronization_summary(&self) -> String {
        let winner = if self.conflict == "vm-wins" {
            "VM"
        } else {
            "Host"
        };
        let count = |value: &str| value.lines().filter(|line| !line.is_empty()).count();
        format!(
            "{winner} wins · {} include · {} exclude",
            count(&self.includes),
            count(&self.ignores)
        )
    }

    /// "Files 0644 · Directories 0755", followed by any fixed UID and GID.
    pub fn permissions_summary(&self) -> String {
        let mut parts = vec![
            format!("Files {}", self.file_mode),
            format!("Directories {}", self.directory_mode),
        ];
        for (name, value) in [("UID", &self.uid), ("GID", &self.gid)] {
            if !value.is_empty() {
                parts.push(format!("{name} {value}"));
            }
        }
        parts.join(" · ")
    }

    pub fn limits_summary(&self) -> &'static str {
        if self.limits == limit_strings(&Limits::default()) {
            "Defaults"
        } else {
            "Custom"
        }
    }
}
