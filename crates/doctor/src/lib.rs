//! Host readiness checks: the direct-mode preflight gate and the full `firemage doctor` report.
mod binaries;
mod cgroups;
mod check;
mod hardware;
mod listen;
mod paths;
pub mod preflight;
mod report;
mod run;
mod scope;
mod source;
mod tools;

pub use check::{CATALOG, Check, Group, Status};
pub use preflight::is_kvm_available;
pub use report::{Report, report};
pub use run::{DoctorReport, Summary, run};
pub use scope::Scope;
pub use source::{Source, SourceView};

#[cfg(test)]
mod tests;
