use super::super::tcp::bind;
use tokio::net::TcpStream;

#[tokio::test]
async fn explicit_ipv6_wildcard_accepts_both_families_and_concrete_binds_do_not() {
    let wildcard = bind("[::]:0".parse().unwrap()).unwrap();
    let port = wildcard.local_addr().unwrap().port();
    for host in ["127.0.0.1", "::1"] {
        let connection = TcpStream::connect((host, port)).await.unwrap();
        let (accepted, _) = wildcard.accept().await.unwrap();
        drop((connection, accepted));
    }
    let concrete = bind("[::1]:0".parse().unwrap()).unwrap();
    let port = concrete.local_addr().unwrap().port();
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    let connection = TcpStream::connect(("::1", port)).await.unwrap();
    concrete.accept().await.unwrap();
    drop(connection);
    let mapped = bind("[::ffff:127.0.0.1]:0".parse().unwrap()).unwrap();
    assert!(mapped.local_addr().unwrap().is_ipv4());
}
