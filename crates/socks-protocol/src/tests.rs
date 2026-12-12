use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn destinations() -> Vec<Address> {
    vec![
        Address::Ip("192.0.2.1:443".parse().unwrap()),
        Address::Ip("[2001:db8::1]:53".parse().unwrap()),
        Address::Domain {
            host: "only-at-proxy.example".into(),
            port: 1234,
        },
    ]
}

#[tokio::test]
async fn address_framing_survives_bytewise_reads_and_preserves_remaining_bytes() {
    for address in destinations() {
        let mut bytes = Vec::new();
        address.encode(&mut bytes).unwrap();
        let (mut reader, mut writer) = tokio::io::duplex(1);
        let writing = tokio::spawn(async move {
            for byte in bytes {
                writer.write_all(&[byte]).await.unwrap();
            }
            writer.write_all(b"payload").await.unwrap();
        });
        assert_eq!(read_address(&mut reader).await.unwrap(), address);
        let mut payload = Vec::new();
        reader.read_to_end(&mut payload).await.unwrap();
        assert_eq!(payload, b"payload");
        writing.await.unwrap();
    }
}

#[test]
fn udp_packets_keep_destinations_and_empty_or_binary_payloads() {
    for address in destinations() {
        for payload in [b"".as_slice(), b"\0binary\xff"] {
            let bytes = encode_datagram(&address, payload).unwrap();
            let (decoded, actual) = decode_datagram(&bytes).unwrap();
            assert_eq!(decoded, address);
            assert_eq!(actual, payload);
            for index in 0..3 {
                let mut invalid = bytes.clone();
                invalid[index] = 1;
                assert!(decode_datagram(&invalid).is_err());
            }
        }
    }
    assert!(encode_datagram(&destinations()[0], &vec![0; MAX_DATAGRAM_BYTES]).is_err());
    assert!(decode_datagram(&vec![0; MAX_DATAGRAM_BYTES + 1]).is_err());
    let zero = Address::Ip("0.0.0.0:0".parse().unwrap());
    assert!(encode_datagram(&zero, b"payload").is_err());
}

#[test]
fn malformed_addresses_never_read_beyond_the_frame() {
    for address in destinations() {
        let mut bytes = Vec::new();
        address.encode(&mut bytes).unwrap();
        for length in 0..bytes.len() {
            assert!(decode_address(&bytes[..length]).is_err());
        }
    }
    for bytes in [
        vec![9, 0, 0],
        vec![3, 0, 0, 80],
        vec![3, 1, 0xff, 0, 80],
        vec![3, 1, 0, 0, 80],
    ] {
        assert!(decode_address(&bytes).is_err());
    }
    // Decoding shares this check, so a guest cannot send a trailing dot past host rules either.
    assert!(decode_address(b"\x03\x0devil.example.\x00\x50").is_err());
    for host in ["", "a b", "a\0b", "a/b", ".", "a..b", "[::1]", "a."] {
        assert!(
            Address::Domain {
                host: host.into(),
                port: 80
            }
            .encode(&mut Vec::new())
            .is_err()
        );
    }
}

#[tokio::test]
async fn request_headers_reject_reserved_bits_and_allow_unspecified_udp_client_tuple() {
    let zero = Address::Ip("0.0.0.0:0".parse().unwrap());
    for command in [
        Command::UdpAssociate,
        Command::Bind,
        Command::Unsupported(9),
    ] {
        let bytes = Request {
            command,
            address: zero.clone(),
        }
        .encode()
        .unwrap();
        assert_eq!(
            read_request(&mut bytes.as_slice()).await.unwrap().command,
            command
        );
    }
    let mut bytes = Request {
        command: Command::Connect,
        address: zero,
    }
    .encode()
    .unwrap();
    assert!(read_request(&mut bytes.as_slice()).await.is_err());
    bytes[1] = 3;
    bytes[2] = 1;
    assert!(read_request(&mut bytes.as_slice()).await.is_err());
    bytes[2] = 0;
    bytes[0] = 4;
    assert!(read_request(&mut bytes.as_slice()).await.is_err());
    assert!(read_greeting(&mut [5, 0].as_slice()).await.is_err());
    assert!(read_greeting(&mut [4, 1, 0].as_slice()).await.is_err());
}

#[tokio::test]
async fn authenticated_udp_negotiation_returns_relay_without_consuming_payload() {
    let (mut client, mut proxy) = tokio::io::duplex(64);
    let relay = Address::Ip("127.0.0.1:40000".parse().unwrap());
    let expected = relay.clone();
    let peer = tokio::spawn(async move {
        assert_eq!(read_greeting(&mut proxy).await.unwrap(), [2]);
        proxy.write_all(&[5, 2]).await.unwrap();
        let mut auth = [0; 13];
        proxy.read_exact(&mut auth).await.unwrap();
        assert_eq!(&auth, b"\x01\x04user\x06secret");
        proxy.write_all(&[1, 0]).await.unwrap();
        let request = read_request(&mut proxy).await.unwrap();
        assert_eq!(request.command, Command::UdpAssociate);
        assert_eq!(request.address, Address::Ip("0.0.0.0:0".parse().unwrap()));
        write_reply(
            &mut proxy,
            &Reply {
                code: 0,
                bound: relay,
            },
        )
        .await
        .unwrap();
        proxy.write_all(b"remaining").await.unwrap();
    });
    let address = client_handshake(
        &mut client,
        Command::UdpAssociate,
        &Address::Ip("0.0.0.0:0".parse().unwrap()),
        Some(("user", "secret")),
    )
    .await
    .unwrap();
    assert_eq!(address, expected);
    let mut remaining = Vec::new();
    client.read_to_end(&mut remaining).await.unwrap();
    assert_eq!(remaining, b"remaining");
    peer.await.unwrap();
}

#[tokio::test]
async fn authentication_downgrade_is_rejected_without_sending_credentials() {
    let (mut client, mut proxy) = tokio::io::duplex(32);
    let peer = tokio::spawn(async move {
        assert_eq!(read_greeting(&mut proxy).await.unwrap(), [2]);
        proxy.write_all(&[5, 0]).await.unwrap();
        let mut rest = Vec::new();
        proxy.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
    });
    let error = client_handshake(
        &mut client,
        Command::Connect,
        &destinations()[0],
        Some(("private-user", "private-password")),
    )
    .await
    .unwrap_err();
    assert!(!error.to_string().contains("private"));
    drop(client);
    peer.await.unwrap();
}
