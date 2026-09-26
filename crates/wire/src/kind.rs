use serde::{Deserialize, Serialize};

/// Lifecycle model: a Persistent VM keeps one live disk; a Job boots a fresh clone per run.
/// The former `keep-alive` and `one-shot` workload modes are accepted as aliases on input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmKind {
    #[serde(alias = "keep-alive")]
    Persistent,
    #[serde(alias = "one-shot")]
    Job,
}

impl VmKind {
    pub fn is_job(self) -> bool {
        self == Self::Job
    }
    /// Kind of a spec without an explicit `kind`: a legacy workload mode wins, then a managed
    /// OCI rootfs implies Job and everything else Persistent. Shared by migration and importers.
    pub fn implied(is_managed_oci: bool, legacy: Option<VmKind>) -> VmKind {
        legacy.unwrap_or(if is_managed_oci {
            Self::Job
        } else {
            Self::Persistent
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Persistent => "Persistent",
            Self::Job => "Job",
        }
    }
}
