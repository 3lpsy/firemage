/// Local builds embed the guest, and release builds read the guest attached to the signed host.
#[cfg(not(feature = "packaged"))]
pub fn bytes() -> Result<&'static [u8], String> {
    Ok(include_bytes!(concat!(env!("OUT_DIR"), "/firemage-guest")))
}

#[cfg(feature = "packaged")]
pub fn bytes() -> Result<&'static [u8], String> {
    firemage_package::guest().map_err(|error| error.to_string())
}
