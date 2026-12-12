use super::connection_result;
use std::{io, time::Duration};

#[tokio::test]
async fn actual_connect_refusal_keeps_generic_rejection_and_debug_errno() {
    let reservation = tokio::net::TcpSocket::new_v4().unwrap();
    reservation.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = reservation.local_addr().unwrap();
    for level in [tracing::Level::INFO, tracing::Level::DEBUG] {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(2), socket.connect(address)).await;
        let error = result.as_ref().unwrap().as_ref().unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ECONNREFUSED));
        let (_guard, captured) = firemage_logging::capture(level);
        let error = connection_result(result).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), "service guest connection failed");
        let text = captured.text();
        if level == tracing::Level::INFO {
            assert!(text.is_empty(), "{text}");
        } else {
            assert!(
                text.contains("DEBUG") && text.contains("backend_connect"),
                "{text}"
            );
            assert!(
                text.contains("ConnectionRefused")
                    && text.contains(&format!("errno={}", libc::ECONNREFUSED)),
                "{text}"
            );
            assert!(!text.contains(&address.to_string()), "{text}");
        }
    }
}
