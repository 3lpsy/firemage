use serde::{Deserialize, Serialize};

/// Filesystem mutations detach inode groups; object mutations change only their own key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceTopology {
    #[default]
    Filesystem,
    Objects,
}
