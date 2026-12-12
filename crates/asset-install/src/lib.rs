mod types;
pub use types::*;
mod file_types;
pub use file_types::*;

#[cfg(target_os = "linux")]
mod archive;
#[cfg(target_os = "linux")]
mod archive_validation;
#[cfg(target_os = "linux")]
mod directory;
#[cfg(target_os = "linux")]
mod directory_listing;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod install;
#[cfg(target_os = "linux")]
mod receipts;
#[cfg(target_os = "linux")]
mod tree;

#[cfg(target_os = "linux")]
pub use files::{install_files, run_file_manifest};
#[cfg(target_os = "linux")]
pub use install::{install, run_manifest};

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests;
