use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
async fn mechanism_negotiation_keeps_guest_identity_and_fd_requests_local() -> Result<()> {
    let (guest, edge_guest) = tokio::io::duplex(8192);
    let (private, edge_private) = tokio::io::duplex(8192);
    let relay = async {
        firemage_hardware_bluetooth::authenticate(
            &mut BufReader::new(edge_guest),
            &mut BufReader::new(edge_private),
        )
        .await
    };
    let client = async {
        let mut guest = BufReader::new(guest);
        for offer in [
            b"\0AUTH EXTERNAL 31303030\r\n".as_slice(),
            b"AUTH DBUS_COOKIE_SHA1 726f6f74\r\n",
        ] {
            guest.write_all(offer).await?;
            let mut reply = String::new();
            guest.read_line(&mut reply).await?;
            assert_eq!(reply, "REJECTED ANONYMOUS\r\n");
        }
        guest
            .write_all(b"AUTH ANONYMOUS 707269766174652d7472616365\r\n")
            .await?;
        let mut reply = String::new();
        guest.read_line(&mut reply).await?;
        assert_eq!(reply, "OK 0123456789abcdef0123456789abcdef\r\n");
        guest.write_all(b"NEGOTIATE_UNIX_FD\r\n").await?;
        reply.clear();
        guest.read_line(&mut reply).await?;
        assert!(reply.starts_with("ERROR "));
        guest.write_all(b"BEGIN\r\n").await?;
        anyhow::Ok(())
    };
    let bus = async {
        let mut private = BufReader::new(private);
        assert_eq!(private.read_u8().await?, 0);
        let mut command = String::new();
        private.read_line(&mut command).await?;
        assert_eq!(command, "AUTH ANONYMOUS\r\n");
        private
            .write_all(b"OK 0123456789abcdef0123456789abcdef\r\n")
            .await?;
        command.clear();
        private.read_line(&mut command).await?;
        assert_eq!(command, "BEGIN\r\n");
        anyhow::Ok(())
    };
    tokio::try_join!(relay, client, bus)?;
    Ok(())
}

#[tokio::test]
async fn begin_cannot_skip_authentication() -> Result<()> {
    let (mut guest, edge_guest) = tokio::io::duplex(128);
    let (private, edge_private) = tokio::io::duplex(128);
    guest.write_all(b"\0BEGIN\r\n").await?;
    assert!(
        firemage_hardware_bluetooth::authenticate(
            &mut BufReader::new(edge_guest),
            &mut BufReader::new(edge_private)
        )
        .await
        .is_err()
    );
    let mut private = BufReader::new(private);
    let mut bytes = Vec::new();
    private.read_to_end(&mut bytes).await?;
    assert_eq!(bytes, [0]);
    Ok(())
}

#[tokio::test]
async fn malformed_auth_offers_are_rejected_without_reaching_the_private_bus() -> Result<()> {
    for offer in [
        b"\0AUTH ANONYMOUS 0\r\n".as_slice(),
        b"\0AUTH ANONYMOUS zz\r\n",
        b"\0AUTH EXTERNAL 0\r\n",
        b"\0AUTH EXTERNAL zz\r\n",
        b"\0AUTH \r\n",
        b"\0AUTH EXTERNAL\t00\r\n",
    ] {
        let (mut guest, edge_guest) = tokio::io::duplex(128);
        let (mut private, edge_private) = tokio::io::duplex(128);
        guest.write_all(offer).await?;
        assert!(
            firemage_hardware_bluetooth::authenticate(
                &mut BufReader::new(edge_guest),
                &mut BufReader::new(edge_private)
            )
            .await
            .is_err()
        );
        let mut bytes = Vec::new();
        private.read_to_end(&mut bytes).await?;
        assert_eq!(bytes, [0]);
    }
    Ok(())
}
