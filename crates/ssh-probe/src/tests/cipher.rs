use crate::{cipher::Opening, exchange::Exchange, wire};
use openssl::symm::{Cipher, Crypter, Mode};
use ring::{aead, hmac};
use zeroize::Zeroizing;

fn exchange() -> Exchange {
    Exchange {
        host: vec![],
        signature: vec![],
        secret: Zeroizing::new(vec![0, 0, 0, 1, 42]),
        hash: vec![7; 32],
        sha512: false,
    }
}
fn encrypted(cipher: &str, mac: &str, sequence: u32) -> Vec<u8> {
    let exchange = exchange();
    let mut message = vec![7];
    message.extend_from_slice(&1u32.to_be_bytes());
    wire::string(&mut message, b"publickey-hostbound@openssh.com");
    wire::string(&mut message, b"0");
    let clear_length = cipher != "aes128-ctr" || mac.contains("-etm@");
    let block = if cipher.starts_with("chacha") { 8 } else { 16 };
    let mut padding = block - (message.len() + 1 + if clear_length { 0 } else { 4 }) % block;
    if padding < 4 {
        padding += block;
    }
    let mut packet = ((message.len() + padding + 1) as u32)
        .to_be_bytes()
        .to_vec();
    packet.push(padding as u8);
    packet.extend(message);
    packet.resize(packet.len() + padding, 0);
    if cipher.starts_with("chacha") {
        let key = exchange.derive(b'D', 64);
        let key =
            aead::chacha20_poly1305_openssh::SealingKey::new(key.as_slice().try_into().unwrap());
        let mut tag = [0; 16];
        key.seal_in_place(sequence, &mut packet, &mut tag);
        packet.extend(tag);
    } else if cipher.contains("gcm") {
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &exchange.derive(b'D', 32)).unwrap();
        let nonce: [u8; 12] = exchange.derive(b'B', 12).as_slice().try_into().unwrap();
        let header: [u8; 4] = packet[..4].try_into().unwrap();
        let tag = aead::LessSafeKey::new(key)
            .seal_in_place_separate_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(header),
                &mut packet[4..],
            )
            .unwrap();
        packet.extend_from_slice(tag.as_ref());
    } else {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &exchange.derive(b'F', 32));
        let mut encrypt = Crypter::new(
            Cipher::aes_128_ctr(),
            Mode::Encrypt,
            &exchange.derive(b'D', 16),
            Some(&exchange.derive(b'B', 16)),
        )
        .unwrap();
        encrypt.pad(false);
        let start = if clear_length { 4 } else { 0 };
        let before = packet.clone();
        let mut output = vec![0; packet.len() + 16];
        let count = encrypt.update(&packet[start..], &mut output).unwrap();
        packet.truncate(start);
        packet.extend_from_slice(&output[..count]);
        let mut signed = sequence.to_be_bytes().to_vec();
        signed.extend_from_slice(if clear_length { &packet } else { &before });
        packet.extend_from_slice(hmac::sign(&key, &signed).as_ref());
    }
    packet
}

#[tokio::test]
async fn every_packet_authentication_mode_rejects_ciphertext_and_tag_tampering() {
    for (cipher, mac) in [
        ("chacha20-poly1305@openssh.com", ""),
        ("aes256-gcm@openssh.com", ""),
        ("aes128-ctr", "hmac-sha2-256-etm@openssh.com"),
        ("aes128-ctr", "hmac-sha2-256"),
    ] {
        let packet = encrypted(cipher, mac, 3);
        let mut reader = packet.as_slice();
        let plain = Opening::new(cipher, mac, &exchange())
            .unwrap()
            .read(&mut reader, 3)
            .await
            .unwrap();
        assert!(crate::extensions::host_bound(&plain).unwrap());
        for index in [20, packet.len() - 1] {
            let mut damaged = packet.clone();
            damaged[index] ^= 1;
            assert!(
                Opening::new(cipher, mac, &exchange())
                    .unwrap()
                    .read(&mut damaged.as_slice(), 3)
                    .await
                    .is_err(),
                "{cipher}/{mac}"
            );
        }
        let mut truncated = &packet[..packet.len() - 1];
        assert!(
            Opening::new(cipher, mac, &exchange())
                .unwrap()
                .read(&mut truncated, 3)
                .await
                .is_err()
        );
        if !cipher.contains("gcm") {
            assert!(
                Opening::new(cipher, mac, &exchange())
                    .unwrap()
                    .read(&mut packet.as_slice(), 2)
                    .await
                    .is_err()
            );
        }
    }
}
