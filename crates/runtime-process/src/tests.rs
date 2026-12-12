#[tokio::test]
async fn stop_refuses_the_server_pid_even_with_its_exact_identity() {
    let pid = std::process::id() as i32;
    let start = super::identity(pid).unwrap();
    let error = super::stop(pid, start.clone()).await.unwrap_err();
    assert!(error.to_string().contains("server process id"));
    assert!(super::is_alive(pid, &start));
}
