use super::*;
use wire::{Reader, string};

fn proposal(fields: &[(usize, &[u8])], follows: bool) -> Vec<u8> {
    let proposal = negotiation::proposal(false).unwrap();
    let mut reader = Reader(&proposal[17..]);
    let mut output = proposal[..17].to_vec();
    for index in 0..10 {
        let old = reader.string().unwrap();
        string(
            &mut output,
            fields
                .iter()
                .find(|(i, _)| *i == index)
                .map_or(old, |(_, value)| value),
        );
    }
    output.push(u8::from(follows));
    output.extend_from_slice(&[0; 4]);
    output
}
#[test]
fn negotiation_is_directional_and_aead_does_not_require_a_mac() {
    let packet = proposal(
        &[
            (2, b"aes128-ctr"),
            (3, b"aes256-gcm@openssh.com"),
            (4, b"hmac-sha2-256"),
            (5, b"unknown-mac"),
        ],
        false,
    );
    let selected = negotiation::negotiate(&packet, false).unwrap();
    assert_eq!(selected.cipher_in, "aes256-gcm@openssh.com");
    let packet = proposal(
        &[
            (2, b"aes256-gcm@openssh.com"),
            (3, b"aes192-ctr"),
            (4, b""),
            (5, b"hmac-sha2-512"),
        ],
        false,
    );
    let selected = negotiation::negotiate(&packet, false).unwrap();
    assert_eq!(selected.cipher_in, "aes192-ctr");
    assert_eq!(selected.mac_in, "hmac-sha2-512");
    assert!(
        negotiation::negotiate(
            &proposal(&[(3, b"aes128-ctr"), (5, b"unknown-mac")], false),
            false
        )
        .is_err()
    );
}
#[test]
fn guessed_packet_uses_actual_first_proposal_entry() {
    for names in [
        b"ext-info-fake,curve25519-sha256".as_slice(),
        b"kex-strict-fake,curve25519-sha256",
    ] {
        assert!(
            negotiation::negotiate(&proposal(&[(0, names)], true), false)
                .unwrap()
                .skip_guess
        );
    }
    assert!(
        !negotiation::negotiate(&proposal(&[(0, b"curve25519-sha256")], true), false)
            .unwrap()
            .skip_guess
    );
    assert!(
        negotiation::negotiate(
            &proposal(
                &[(0, b"curve25519-sha256"), (1, b"unknown-host,ssh-ed25519")],
                true
            ),
            false
        )
        .unwrap()
        .skip_guess
    );
}
#[test]
fn extensions_require_exact_single_typed_version_and_complete_frame() {
    for (values, expected) in [
        (
            vec![(
                b"unknown".as_slice(),
                b"\0\xff\npublickey-hostbound@openssh.com=0".as_slice(),
            )],
            false,
        ),
        (vec![(b"publickey-hostbound@openssh.com", b"0")], true),
        (vec![(b"publickey-hostbound@openssh.com", b"0\n")], false),
        (
            vec![
                (b"publickey-hostbound@openssh.com", b"0"),
                (b"publickey-hostbound@openssh.com", b"0"),
            ],
            false,
        ),
    ] {
        let mut packet = vec![7];
        packet.extend_from_slice(&(values.len() as u32).to_be_bytes());
        for (name, value) in values {
            string(&mut packet, name);
            string(&mut packet, value);
        }
        assert_eq!(extensions::host_bound(&packet).unwrap(), expected);
        packet.push(0);
        assert!(extensions::host_bound(&packet).is_err());
    }
    assert!(extensions::host_bound(&[7, 255, 255, 255, 255]).is_err());
}
#[test]
fn wire_bounds_and_positive_integers_are_checked() {
    for bytes in [b"".as_slice(), &[0], &[0x80], &[0, 1], &[0, 0x80, 0]] {
        assert!(wire::positive(bytes, 1).is_err());
    }
    assert_eq!(wire::positive(&[0, 0x80], 1).unwrap(), &[0x80]);
    assert!(framing::ensure_length(35000).is_ok());
    assert!(framing::ensure_length(wire::MAX_PACKET).is_err());
}
#[test]
fn x25519_low_order_keys_are_rejected() {
    for first in [0, 1] {
        let mut peer = [0; 32];
        peer[0] = first;
        let (key, _) = curve::Curve::generate(false).unwrap();
        assert!(key.shared(&peer).is_err());
    }
}

#[test]
fn identification_accepts_utf8_comments_but_requires_software_and_no_controls() {
    for line in [
        "SSH-2.0-Server",
        "SSH-1.99-Server",
        "SSH-2.0-Server français",
    ] {
        framing::ensure_identification(line.as_bytes()).unwrap();
    }
    for line in [
        "SSH-1.99-",
        "SSH-2.0-",
        "SSH-2.0- comment",
        "SSH-2.0-Server\0",
        "SSH-2.0-Server a\rb",
    ] {
        assert!(framing::ensure_identification(line.as_bytes()).is_err());
    }
}

#[tokio::test]
async fn plaintext_framing_accepts_rfc_minimum_and_rejects_oversize_before_allocation() {
    use tokio::io::AsyncWriteExt;
    let (left, right) = tokio::io::duplex(65536);
    let mut sender = framing::Transport::new(left);
    let mut receiver = framing::Transport::new(right);
    let message = vec![42; 32768];
    sender.send_plain(&message).await.unwrap();
    assert_eq!(receiver.read_plain().await.unwrap(), message);
    sender.io.write_u32(u32::MAX).await.unwrap();
    assert!(receiver.read_plain().await.is_err());
}

#[path = "tests/cipher_tests.rs"]
mod cipher_tests;

#[tokio::test]
async fn strict_exchange_rejects_messages_before_initial_kexinit() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let (client, server) = tokio::io::duplex(65536);
    let task = tokio::spawn(async move {
        let mut server = framing::Transport::new(server);
        server.io.write_all(b"SSH-2.0-Test\r\n").await.unwrap();
        let mut line = String::new();
        server.io.read_line(&mut line).await.unwrap();
        server.read_plain().await.unwrap();
        let mut noise = vec![2];
        string(&mut noise, b"untrusted");
        server.send_plain(&noise).await.unwrap();
        let packet = proposal(
            &[(0, b"curve25519-sha256,kex-strict-s-v00@openssh.com")],
            false,
        );
        server.send_plain(&packet).await.unwrap();
    });
    let result = probe(client, Options::default(), |_| {
        panic!("host verifier must not run")
    })
    .await;
    assert!(result.unwrap_err().to_string().contains("not the first"));
    task.await.unwrap();
}
#[tokio::test]
async fn dh_shared_secret_keeps_its_exact_length() {
    // A unit exponent makes the secret equal the peer value, chosen one byte shorter than the
    // group so a group-size buffer would append a zero to it.
    let key = openssl::dh::Dh::from_pqg(
        openssl::bn::BigNum::get_rfc3526_prime_2048().unwrap(),
        None,
        openssl::bn::BigNum::from_u32(2).unwrap(),
    )
    .unwrap()
    .set_key(
        openssl::bn::BigNum::from_u32(2).unwrap(),
        openssl::bn::BigNum::from_u32(1).unwrap(),
    )
    .unwrap();
    let mut peer = vec![0x40];
    peer.resize(255, 0x5a);
    assert_eq!(dh::shared(key, &peer).await.unwrap().to_vec(), peer);
}
#[tokio::test]
async fn dh_rejects_out_of_range_peers_and_unbounded_groups() {
    for peer in [vec![0], vec![1]] {
        let key = dh::fixed("diffie-hellman-group14-sha256").await.unwrap();
        assert!(dh::shared(key, &peer).await.is_err());
    }
    let key = dh::fixed("diffie-hellman-group14-sha256").await.unwrap();
    let mut last = key.prime_p().to_owned().unwrap();
    last.sub_word(1).unwrap();
    let mut peer = Vec::new();
    wire::mpint(&mut peer, &last.to_vec());
    assert!(dh::shared(key, &peer[4..]).await.is_err());
    assert!(dh::group(&vec![1; 1025], &[2]).await.is_err());
    assert!(dh::group(&[23], &[2]).await.is_err());
}
