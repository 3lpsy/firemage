use super::EncodedLength;
use std::io::Write;

#[test]
fn encoded_length_overflow_leaves_the_previous_count_unchanged() {
    let mut length = EncodedLength(usize::MAX - 1);
    assert!(length.write(&[0, 1]).is_err());
    assert_eq!(length.0, usize::MAX - 1);
    assert_eq!(length.write(&[0]).unwrap(), 1);
    assert_eq!(length.0, usize::MAX);
    assert_eq!(length.write(&[]).unwrap(), 0);
    assert!(length.write(&[0]).is_err());
    assert_eq!(length.0, usize::MAX);
}
