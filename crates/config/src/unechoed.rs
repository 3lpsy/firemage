use clap::{builder::TypedValueParser, error::ErrorKind};

/// A clap value parser for secret-bearing arguments: clap's own errors print
/// `invalid value '<value>'`, this one names only the argument and the reason.
#[derive(Clone)]
pub(crate) struct Unechoed<T>(pub fn(&str) -> Result<T, String>);

impl<T: Clone + Send + Sync + 'static> TypedValueParser for Unechoed<T> {
    type Value = T;

    fn parse_ref(
        &self,
        command: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<T, clap::Error> {
        let name = arg.map_or_else(|| "argument".to_owned(), |arg| arg.get_id().to_string());
        let failure = |kind, message: String| {
            clap::Error::raw(kind, format!("invalid value for '{name}': {message}\n"))
                .with_cmd(command)
        };
        let text = value
            .to_str()
            .ok_or_else(|| failure(ErrorKind::InvalidUtf8, "not UTF-8".to_owned()))?;
        (self.0)(text).map_err(|message| failure(ErrorKind::ValueValidation, message))
    }
}
