mod bundle;
mod metadata;
mod resolver;
pub use bundle::*;
pub use firemage_credentials_types::{MetadataProfile, ProviderSource};
pub use resolver::*;
#[cfg(test)]
mod test_http;

mod metadata_route;
pub use metadata_route::{MetadataRoute, MetadataRouteResolver};
