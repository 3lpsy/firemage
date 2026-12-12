use super::extract_with;
use tokio::process::Command;

#[tokio::test]
async fn path_reader_returns_binary_bytes_and_rejects_parser_errors() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "printf '\\000\\377hello'"]);
    assert_eq!(
        extract_with(&mut command, "file").await.unwrap(),
        b"\0\xffhello"
    );

    let mut command = Command::new("/bin/sh");
    command.args(["-c", "printf partial; printf 'File not found\\n' >&2"]);
    let error = extract_with(&mut command, "missing").await.unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("reading /missing"), "{message}");
    assert!(message.contains("File not found"), "{message}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancelling_path_reader_terminates_the_parser() {
    let directory = tempfile::tempdir().unwrap();
    let pid_file = directory.path().join("reader.pid");
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        "printf '%s' \"$$\" > \"$1\"; printf partial; exec sleep 30",
        "reader",
    ]);
    command.arg(&pid_file);
    let task = tokio::spawn(async move { extract_with(&mut command, "file").await });
    let pid = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(bytes) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = bytes.parse::<u32>()
            {
                break pid;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while std::path::Path::new("/proc").join(pid.to_string()).exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled extraction left its parser running");
}
