use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub binding: String,
    pub action: Action,
    pub allowed: bool,
    pub reason: Reason,
    pub remote_user: Option<String>,
    pub destination_verified: bool,
    pub require_host_bound: bool,
    pub host_fingerprint: Option<String>,
    pub duration_ms: u64,
    pub queue_wait_ms: u64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Sign,
    SessionBind,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Allowed,
    PolicyDenied,
    BackendDenied,
    MalformedRequest,
    CertificateExpired,
    HostNotApproved,
    HostCertificateInvalid,
    UserNotPermitted,
    PurposeMismatch,
    SessionMismatch,
    HostBoundRequired,
    AlgorithmNotPermitted,
}
impl Event {
    pub fn is_valid(&self) -> bool {
        self.binding.len() == 36
            && self
                .binding
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
            && self.host_fingerprint.as_ref().is_none_or(|value| {
                value.len() <= 100
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b":+/=".contains(&byte))
            })
            && self.remote_user.as_ref().is_none_or(|user| {
                user.len() <= 128
                    && user
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte))
            })
    }
}

impl Reason {
    pub fn description(self) -> (&'static str, &'static str) {
        match self {
            Self::Allowed => ("allowed", "Credential operation succeeded."),
            Self::PolicyDenied => (
                "policy_denied",
                "This operation is not permitted by the credential grant.",
            ),
            Self::BackendDenied => (
                "backend_denied",
                "The SSH backend refused the credential operation.",
            ),
            Self::MalformedRequest => (
                "malformed_request",
                "The SSH agent request is malformed or exceeds the supported limits.",
            ),
            Self::CertificateExpired => (
                "certificate_not_current",
                "The credential certificate is expired or not valid yet.",
            ),
            Self::HostNotApproved => (
                "host_not_approved",
                "The SSH server presented a key that is not approved by this grant's server trust.",
            ),
            Self::HostCertificateInvalid => (
                "host_certificate_invalid",
                "The SSH host certificate is invalid, expired, or does not name the configured server.",
            ),
            Self::UserNotPermitted => (
                "user_not_permitted",
                "The requested SSH username is not permitted by this grant.",
            ),
            Self::PurposeMismatch => (
                "purpose_mismatch",
                "This credential cannot sign the requested purpose or namespace.",
            ),
            Self::SessionMismatch => (
                "session_mismatch",
                "The SSH request does not match its verified session and host key.",
            ),
            Self::HostBoundRequired => (
                "host_bound_required",
                "This grant requires host-bound SSH authentication; configure a compatible SSH client and server.",
            ),
            Self::AlgorithmNotPermitted => (
                "algorithm_not_permitted",
                "The requested signature algorithm is disabled or does not match this credential.",
            ),
        }
    }
}
impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description().1)
    }
}
impl std::error::Error for Reason {}
