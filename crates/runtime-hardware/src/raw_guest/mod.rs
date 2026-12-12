mod attach;
mod capability;
mod control;
mod framing;

pub(crate) use attach::RawGuestAttachment;
pub(super) use capability::GuestUsb;

#[cfg(test)]
mod tests;
