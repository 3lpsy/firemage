//! Argument forms of the resource documents: every create verb accepts either `--file` or
//! the fields as flags, so a workflow can stay one readable command per resource.
mod network;
mod policy;
mod proxy;
mod vm;

pub use network::NetworkArgs;
pub use policy::{PolicyArgs, PolicyFile};
pub use proxy::ProxyArgs;
pub use vm::VmArgs;

/// A document path and field flags are alternatives; naming both is a mistake.
fn ensure_exclusive(file: bool, fields: bool, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !(file && fields),
        "{what}: give --file or the field flags, not both"
    );
    anyhow::ensure!(file || fields, "{what}: give --file or the field flags");
    Ok(())
}

#[cfg(test)]
mod tests;
