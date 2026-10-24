use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum AdmissionReason {
    QueueFull,
    PendingSynchronization,
    Revoked,
}
#[derive(Debug)]
pub struct AdmissionDeferred {
    pub reason: AdmissionReason,
}
impl std::fmt::Display for AdmissionDeferred {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self.reason {
            AdmissionReason::Revoked => "mount operation superseded by revocation",
            AdmissionReason::QueueFull => "mount operation admission deferred: queue full",
            AdmissionReason::PendingSynchronization => {
                "mount operation admission deferred: synchronization pending"
            }
        })
    }
}
impl std::error::Error for AdmissionDeferred {}
pub fn is_admission_deferred(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|error| error.downcast_ref::<AdmissionDeferred>().is_some())
}
