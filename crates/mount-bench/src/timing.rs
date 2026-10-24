#[cfg(feature = "benchmark-faults")]
mod enabled;
#[cfg(feature = "benchmark-faults")]
pub use enabled::Reporter;

#[cfg(not(feature = "benchmark-faults"))]
pub struct Reporter;

#[cfg(not(feature = "benchmark-faults"))]
impl Reporter {
    pub fn start(
        _: std::sync::Arc<crate::progress::Channel>,
        _: Option<usize>,
    ) -> std::io::Result<Self> {
        Err(std::io::Error::other(
            "batch timing is unavailable in this binary",
        ))
    }
}
