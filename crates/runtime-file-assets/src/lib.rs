mod attachments;
mod catalog;
mod download;
mod fetch;
mod git;
mod host;
mod identity;
mod import;
mod operations;
mod page;
mod refresh;
mod replace;
mod source;
mod text;
mod trust;
mod upload;
mod userdata;
pub use download::{FileAssetDownload, VerifiedContent};
pub use firemage_catalog_files::{TooLarge, Upload};
pub use host::{FileAssets, FileAssetsHost};
pub use identity::normalize_attachment_ids;

#[cfg(any(test, feature = "source-fixture"))]
pub mod fixture;

#[cfg(test)]
mod tests;
