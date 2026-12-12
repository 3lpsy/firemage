use super::*;

#[test]
fn hashes_short_writes_and_rejects_incomplete_or_corrupted_content() {
    struct Short(Vec<u8>);
    impl Write for Short {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = bytes.len().min(3);
            self.0.extend_from_slice(&bytes[..count]);
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let bytes = b"logical payload\0\0\0";
    let digest = Sha256::digest(bytes).into();
    let mut target = Short(Vec::new());
    let mut writer = VerifiedWriter::new(&mut target, bytes.len() as u64);
    writer.write_all(bytes).unwrap();
    writer.finish(digest).unwrap();
    assert_eq!(target.0, bytes);
    let mut short = VerifiedWriter::new(Vec::new(), bytes.len() as u64);
    short.write_all(&bytes[..4]).unwrap();
    assert!(short.finish(digest).is_err());
    let mut corrupt = VerifiedWriter::new(Vec::new(), bytes.len() as u64);
    corrupt.write_all(&vec![1; bytes.len()]).unwrap();
    assert!(corrupt.finish(digest).is_err());
}

#[test]
fn rejects_excess_bytes_before_writing_them() {
    let mut target = Vec::new();
    let mut writer = VerifiedWriter::new(&mut target, 3);
    assert!(writer.write_all(b"four").is_err());
    assert!(target.is_empty());
}
