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
#[path = "tests/doctor_tests.rs"]
mod doctor_tests;
#[cfg(test)]
#[path = "tests/gate_tests.rs"]
mod gate_tests;
#[cfg(test)]
#[path = "tests/listen_tests.rs"]
mod listen_tests;
#[cfg(test)]
#[path = "tests/scope_tests.rs"]
mod scope_tests;
