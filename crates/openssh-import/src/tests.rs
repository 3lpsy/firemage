use super::{container::Envelope, parse, scalar};
use ssh_encoding::Encode;
use ssh_key::{Algorithm, Cipher, Kdf, PrivateKey};

#[test]
fn positive_scalar_widths_preserve_values_and_reject_malformed_mpints() {
    for width in [32, 48, 66] {
        let mut legacy = vec![0; width];
        legacy[width - 1] = 1;
        for value in [vec![1], vec![0, 0x80], legacy] {
            let decoded = scalar::normalize(&value, width).unwrap();
            assert_eq!(&decoded[width - value.len()..], value);
        }
        let mut high = vec![0; width + 1];
        high[1] = 0x80;
        assert_eq!(*scalar::normalize(&high, width).unwrap(), high);
        for invalid in [
            vec![],
            vec![0],
            vec![0; width],
            vec![0x80],
            vec![0xff; width],
            vec![0, 1],
            vec![0; width + 1],
            vec![1; width + 1],
            vec![0; width + 2],
        ] {
            assert!(scalar::normalize(&invalid, width).is_err());
        }
    }
}

#[test]
fn upstream_ciphers_remain_supported_and_authenticated_tags_are_checked() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    for cipher in [
        Cipher::Aes128Cbc,
        Cipher::Aes192Cbc,
        Cipher::Aes256Cbc,
        Cipher::Aes128Ctr,
        Cipher::Aes192Ctr,
        Cipher::Aes256Ctr,
        Cipher::Aes128Gcm,
        Cipher::Aes256Gcm,
        Cipher::ChaCha20Poly1305,
    ] {
        let encrypted = key
            .encrypt_with_cipher(&mut rand::rngs::OsRng, cipher, "password")
            .unwrap();
        let mut bytes = encrypted.to_bytes().unwrap();
        let (decoded, protected) = parse(&bytes, b"password").unwrap();
        assert!(protected);
        assert_eq!(decoded.public_key(), key.public_key());
        assert_eq!(decoded.key_data(), key.key_data());
        assert!(parse(&bytes, b"wrong").is_err());
        if cipher.has_tag() {
            *bytes.last_mut().unwrap() ^= 1;
            assert!(
                parse(&bytes, b"password").is_err(),
                "accepted altered authentication tag"
            );
        }
    }
}

#[test]
fn original_alignment_checkints_padding_public_key_and_trailing_bytes_are_validated() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let bytes = key.to_bytes().unwrap();
    let envelope = Envelope::parse(&bytes).unwrap();
    let mut plain = envelope.private.to_vec();
    assert!(envelope.decode(&plain[..plain.len() - 1]).is_err());
    plain[0] ^= 1;
    assert!(envelope.decode(&plain).is_err());
    plain[0] ^= 1;
    *plain.last_mut().unwrap() = 0xff;
    assert!(envelope.decode(&plain).is_err());
    let mut altered = bytes.to_vec();
    altered.push(0);
    assert!(parse(&altered, b"").is_err());
    let public = key.public_key().to_bytes().unwrap();
    let offset = bytes
        .windows(public.len())
        .position(|value| value == public)
        .unwrap();
    let mut mismatch = bytes.to_vec();
    mismatch[offset + public.len() - 1] ^= 1;
    assert!(
        parse(&mismatch, b"").is_err(),
        "accepted a different envelope public key"
    );
    for end in 0..bytes.len() {
        assert!(
            parse(&bytes[..end], b"").is_err(),
            "accepted truncated container at {end}"
        );
    }
}

#[test]
fn excessive_or_invalid_bcrypt_parameters_are_rejected_before_password_work() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let key = key.encrypt(&mut rand::rngs::OsRng, "password").unwrap();
    for (rounds, salt_size) in [(0, 16), (65, 16), (u32::MAX, 16), (16, 15), (16, 65)] {
        let mut bytes = b"openssh-key-v1\0".to_vec();
        key.cipher().encode(&mut bytes).unwrap();
        Kdf::Bcrypt {
            salt: vec![0; salt_size],
            rounds,
        }
        .encode(&mut bytes)
        .unwrap();
        1u32.encode(&mut bytes).unwrap();
        key.public_key()
            .to_bytes()
            .unwrap()
            .as_slice()
            .encode(&mut bytes)
            .unwrap();
        key.key_data()
            .encrypted()
            .unwrap()
            .encode(&mut bytes)
            .unwrap();
        let error = parse(&bytes, b"password").unwrap_err().to_string();
        assert!(error.contains("bcrypt limit"), "{error}");
    }
}

#[test]
fn already_aligned_private_blocks_need_no_padding() {
    let mut key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let comment_len = (8 - (8 + key.key_data().encoded_len().unwrap() + 4) % 8) % 8;
    key.set_comment("c".repeat(comment_len));
    let bytes = key.to_bytes().unwrap();
    let (decoded, protected) = parse(&bytes, b"").unwrap();
    assert!(!protected);
    assert_eq!(decoded.comment(), key.comment());
    assert_eq!(decoded.key_data(), key.key_data());
}
