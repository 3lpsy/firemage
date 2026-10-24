mod auth;
mod client;
mod download;
mod head;
mod manifest;
mod pull;
mod resolve;

pub(crate) use client::Registry;
pub(crate) use download::ensure_digest;
pub(crate) use manifest::architecture;
pub(crate) use pull::Pull;

#[cfg(test)]
mod tests;
