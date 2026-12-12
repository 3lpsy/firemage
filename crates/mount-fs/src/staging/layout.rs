use firemage_mount_sync::MAX_BATCH_OPERATIONS;
use std::ffi::CString;

#[derive(Clone, Copy)]
pub(super) enum Layout {
    Single,
    Batch(usize),
}
impl Layout {
    pub(super) fn marker(self, name: &[u8]) -> Vec<u8> {
        match self {
            Self::Single => name.to_vec(),
            Self::Batch(count) => {
                let mut value = format!("v2:{count}:").into_bytes();
                value.extend_from_slice(name);
                value
            }
        }
    }
    pub(super) fn parse(marker: &[u8], name: &[u8]) -> Option<Self> {
        if marker == name {
            return Some(Self::Single);
        }
        let value = marker.strip_prefix(b"v2:")?;
        let end = value.iter().position(|byte| *byte == b':')?;
        let count: usize = std::str::from_utf8(&value[..end]).ok()?.parse().ok()?;
        if !(1..=MAX_BATCH_OPERATIONS).contains(&count)
            || count.to_string().as_bytes() != &value[..end]
            || &value[end + 1..] != name
        {
            return None;
        }
        Some(Self::Batch(count))
    }
    pub(super) fn count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Batch(count) => count,
        }
    }
    pub(super) fn slot(self, index: usize) -> std::io::Result<CString> {
        if index >= self.count() {
            return Err(std::io::Error::other("invalid mount staging slot"));
        }
        match self {
            Self::Single => Ok(c"entry".to_owned()),
            Self::Batch(_) => {
                CString::new(format!("slot-{index:02}")).map_err(std::io::Error::other)
            }
        }
    }
    pub(super) fn is_allowed(self, name: &[u8]) -> bool {
        (0..self.count()).any(|index| self.slot(index).is_ok_and(|slot| slot.as_bytes() == name))
    }
}
