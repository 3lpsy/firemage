use super::*;
use tokio::{io::AsyncWriteExt, net::TcpListener};
#[tokio::test]
async fn metadata_requires_v2_and_returns_one_expiring_bundle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        for index in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = crate::test_http::request(&mut stream).await;
            let body = match index {
                0 => {
                    assert!(request.starts_with("PUT /latest/api/token "));
                    assert!(request.contains("x-aws-ec2-metadata-token-ttl-seconds: 60"));
                    "token"
                }
                1 => {
                    assert!(request.contains("x-aws-ec2-metadata-token: token"));
                    "allowed-role"
                }
                _ => {
                    assert!(request.starts_with(
                        "GET /latest/meta-data/iam/security-credentials/allowed-role "
                    ));
                    r#"{"Code":"Success","AccessKeyId":"access","SecretAccessKey":"secret","Token":"session","Expiration":"2099-01-01T00:00:00Z"}"#
                }
            };
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let profile = MetadataProfile {
        connection: serde_json::from_str(r#"{"route":{"mode":"direct"}}"#).unwrap(),
        endpoint: format!("http://{address}"),
        allow_loopback: true,
    };
    let creds = fetch(&firemage_outbound::metadata_client().unwrap(), &profile)
        .await
        .unwrap();
    assert_eq!(creds.access_key, "access");
    assert_eq!(creds.session_token.as_deref(), Some("session"));
    assert!(creds.expires_at.is_some());
    assert!(!format!("{creds:?}").contains("secret"));
    task.await.unwrap();
}
#[tokio::test]
async fn metadata_redirects_are_not_followed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(
            crate::test_http::request(&mut stream)
                .await
                .starts_with("PUT ")
        );
        stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
    });
    assert!(
        fetch(
            &firemage_outbound::metadata_client().unwrap(),
            &MetadataProfile {
                connection: serde_json::from_str(r#"{"route":{"mode":"direct"}}"#).unwrap(),
                endpoint: format!("http://{address}"),
                allow_loopback: true
            }
        )
        .await
        .is_err()
    );
    task.await.unwrap();
}
