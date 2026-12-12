use crate::{Expected, Kind};

/// `anyhow::Context` that also marks the failure as anticipated: an `Option` that is `None`
/// or an `Err` becomes an error of `kind` whose message is `context`.
pub trait ExpectedContext<T> {
    fn expected<C: std::fmt::Display>(self, kind: Kind, context: C) -> anyhow::Result<T>;

    /// Request data the caller can correct (400).
    fn context_invalid<C: std::fmt::Display>(self, context: C) -> anyhow::Result<T>
    where
        Self: Sized,
    {
        self.expected(Kind::Invalid, context)
    }
}

impl<T> ExpectedContext<T> for Option<T> {
    fn expected<C: std::fmt::Display>(self, kind: Kind, context: C) -> anyhow::Result<T> {
        self.ok_or_else(|| Expected::new(kind, context.to_string()).into())
    }
}

impl<T, E: Into<anyhow::Error>> ExpectedContext<T> for Result<T, E> {
    fn expected<C: std::fmt::Display>(self, kind: Kind, context: C) -> anyhow::Result<T> {
        self.map_err(|error| {
            error
                .into()
                .context(Expected::new(kind, context.to_string()))
        })
    }
}

/// Marks any error as anticipated with `kind`, keeping its message, cause chain and downcasts;
/// alternate formatting (`{:#}`) shows the top message twice.
pub fn mark(kind: Kind, error: impl Into<anyhow::Error>) -> anyhow::Error {
    let error = error.into();
    let message = error.to_string();
    error.context(Expected::new(kind, message))
}
