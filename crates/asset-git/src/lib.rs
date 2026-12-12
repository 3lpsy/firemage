//! Git fetches use authorized routes; only local object and checkout operations reach libgit2.
mod archive;
mod checkout;
mod checkout_files;
mod context;
mod failure;
mod fetch;
mod gitmodules;
mod http;
mod pack;
mod ssh;
mod transport;
pub use context::{FetchContext, HostTrust};
pub use fetch::{GitCheckout, fetch};
