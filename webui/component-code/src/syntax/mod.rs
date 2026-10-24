mod json;
mod language;
mod shell;
mod token;
mod toml;
mod yaml;
pub use language::{PAINT_MAX_BYTES, Syntax, is_likely_text};
pub use token::{Class, Line};
