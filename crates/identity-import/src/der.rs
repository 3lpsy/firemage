#[derive(Clone, Copy)]
pub(crate) struct Value<'a> {
    pub tag: u8,
    pub bytes: &'a [u8],
}
impl<'a> Value<'a> {
    pub fn children(self) -> anyhow::Result<Vec<Self>> {
        anyhow::ensure!(self.tag & 0x20 != 0, "expected a structured key container");
        values(self.bytes)
    }
    pub fn integer(self) -> anyhow::Result<u64> {
        anyhow::ensure!(
            self.tag == 2
                && !self.bytes.is_empty()
                && self.bytes.len() <= 9
                && self.bytes[0] & 0x80 == 0,
            "invalid key derivation parameter"
        );
        let mut result = 0u64;
        for byte in self.bytes {
            result = result
                .checked_mul(256)
                .and_then(|v| v.checked_add(*byte as u64))
                .ok_or_else(|| anyhow::anyhow!("key derivation parameter is too large"))?;
        }
        Ok(result)
    }
    pub fn is_oid(self, value: &[u8]) -> bool {
        self.tag == 6 && self.bytes == value
    }
}
pub(crate) fn values(mut bytes: &[u8]) -> anyhow::Result<Vec<Value<'_>>> {
    let mut values = Vec::new();
    while !bytes.is_empty() {
        anyhow::ensure!(
            values.len() < 4096 && bytes.len() >= 2,
            "invalid or oversized key container"
        );
        let tag = bytes[0];
        anyhow::ensure!(tag & 0x1f != 0x1f, "unsupported key container tag");
        let first = bytes[1];
        let (length, header) = if first & 0x80 == 0 {
            (first as usize, 2)
        } else {
            let count = (first & 0x7f) as usize;
            anyhow::ensure!(
                (1..=4).contains(&count) && bytes.len() >= 2 + count && bytes[2] != 0,
                "invalid key container length"
            );
            let length = bytes[2..2 + count]
                .iter()
                .fold(0usize, |value, byte| value * 256 + *byte as usize);
            anyhow::ensure!(length >= 128, "noncanonical key container length");
            (length, count + 2)
        };
        anyhow::ensure!(header + length <= bytes.len(), "truncated key container");
        values.push(Value {
            tag,
            bytes: &bytes[header..header + length],
        });
        bytes = &bytes[header + length..];
    }
    Ok(values)
}
pub(crate) fn root(bytes: &[u8]) -> anyhow::Result<Value<'_>> {
    let values = values(bytes)?;
    anyhow::ensure!(
        values.len() == 1 && values[0].tag == 0x30,
        "expected one DER key container"
    );
    Ok(values[0])
}
