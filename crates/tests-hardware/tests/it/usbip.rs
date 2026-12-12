#![allow(unsafe_code)]
use firemage_usbip_protocol::{DescriptorLayout, HEADER_BYTES};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    time::Duration,
};

const DEVICE: u32 = 0x0001_0002;

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn confined_relay_transfers_both_directions_and_parent_death_closes_streams() {
    let (mut kernel, kernel_peer) = UnixStream::pair().unwrap();
    let (mut guest, guest_peer) = UnixStream::pair().unwrap();
    let (observer, observer_peer) = UnixStream::pair().unwrap();
    for stream in [&kernel, &guest, &observer] {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
    }
    let descriptors = [
        kernel_peer.as_raw_fd(),
        guest_peer.as_raw_fd(),
        observer_peer.as_raw_fd(),
    ];
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    let mut command = Command::new(env!("CARGO_BIN_EXE_firemage-test-usbip"));
    command
        .arg("--synthetic")
        .args([
            descriptors[0].to_string(),
            descriptors[1].to_string(),
            descriptors[2].to_string(),
            if uid == 0 { 65534 } else { uid }.to_string(),
            if gid == 0 { 65534 } else { gid }.to_string(),
        ])
        .stdout(Stdio::piped());
    unsafe {
        command.pre_exec(move || {
            for descriptor in descriptors {
                if libc::fcntl(descriptor, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut process = Running(command.spawn().unwrap());
    drop((kernel_peer, guest_peer, observer_peer));

    // The synthetic host controls descriptors and cached layout; the worker remains production code.
    let usb = usb_descriptors();
    let layout = DescriptorLayout::parse(&usb).unwrap();
    let mut observer = BufReader::new(observer);
    observation_request(&mut observer, "initial");
    let initial = serde_json::json!({
        "devid": DEVICE, "descriptors": usb,
        "observed": layout.expected_layout(0, &[]).unwrap(),
    });
    writeln!(observer.get_mut(), "{initial}").unwrap();
    let output = process.0.stdout.take().unwrap();
    let mut readiness = libc::pollfd {
        fd: output.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    assert_eq!(
        unsafe { libc::poll(&mut readiness, 1, 15000) },
        1,
        "relay readiness timed out"
    );
    let mut line = String::new();
    BufReader::new(output).read_line(&mut line).unwrap();
    let ready: serde_json::Value =
        serde_json::from_str(&line).expect("relay failed before readiness");
    assert_eq!(ready["ready"], true);
    assert_eq!(ready["production_validator"], true);

    // Configuration success stays held until the trusted observer confirms the new endpoint layout.
    let mut configure = submit(1, 0, 0, 0);
    configure[40..48].copy_from_slice(&[0, 9, 1, 0, 0, 0, 0, 0]);
    exchange(&mut guest, &mut kernel, &configure);
    let completed = completion(1, 0);
    kernel.write_all(&completed).unwrap();
    observation_request(&mut observer, "observe");
    let mut byte = 0_u8;
    assert_eq!(
        unsafe {
            libc::recv(
                guest.as_raw_fd(),
                (&mut byte as *mut u8).cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        },
        -1,
        "configuration completion escaped before trusted observation"
    );
    assert_eq!(
        std::io::Error::last_os_error().kind(),
        std::io::ErrorKind::WouldBlock
    );
    writeln!(
        observer.get_mut(),
        "{}",
        serde_json::to_string(&layout.expected_layout(1, &[]).unwrap()).unwrap()
    )
    .unwrap();
    receive(&mut guest, &completed);

    let payload: Vec<_> = (0..65536).map(|value| value as u8).collect();
    let mut outgoing = submit(2, 0, 1, payload.len());
    outgoing.extend_from_slice(&payload);
    exchange(&mut guest, &mut kernel, &outgoing);
    exchange(&mut kernel, &mut guest, &completion(2, payload.len()));

    exchange(&mut guest, &mut kernel, &submit(3, 1, 1, payload.len()));
    let mut incoming = completion(3, payload.len());
    incoming.extend(payload.iter().rev());
    exchange(&mut kernel, &mut guest, &incoming);

    // Leave a real pending request so parent death must revoke the live confined worker.
    exchange(&mut guest, &mut kernel, &submit(4, 1, 1, payload.len()));
    process.0.kill().unwrap();
    process.0.wait().unwrap();
    assert_eq!(kernel.read(&mut [0]).unwrap(), 0);
    assert_eq!(guest.read(&mut [0]).unwrap(), 0);
    assert_eq!(observer.get_mut().read(&mut [0]).unwrap(), 0);
}

fn usb_descriptors() -> Vec<u8> {
    vec![
        18, 1, 0, 2, 0, 0, 0, 64, 0x34, 0x12, 0x78, 0x56, 0, 1, 0, 0, 0, 1, 9, 2, 32, 0, 1, 1, 0,
        0x80, 50, 9, 4, 0, 0, 2, 0xff, 0, 0, 0, 7, 5, 1, 2, 64, 0, 0, 7, 5, 0x81, 2, 64, 0, 0,
    ]
}

fn observation_request(stream: &mut BufReader<UnixStream>, operation: &str) {
    let mut line = String::new();
    stream.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        serde_json::json!({"op": operation})
    );
}

fn submit(sequence: u32, direction: u32, endpoint: u32, length: usize) -> Vec<u8> {
    let mut frame = vec![0; HEADER_BYTES];
    for (offset, value) in [
        (0, 1),
        (4, sequence),
        (8, DEVICE),
        (12, direction),
        (16, endpoint),
        (24, length as u32),
    ] {
        frame[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    frame
}

fn completion(sequence: u32, length: usize) -> Vec<u8> {
    let mut frame = vec![0; HEADER_BYTES];
    for (offset, value) in [(0, 3), (4, sequence), (24, length as u32)] {
        frame[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    frame
}

fn receive(stream: &mut UnixStream, expected: &[u8]) {
    let mut received = vec![0; expected.len()];
    stream.read_exact(&mut received).unwrap();
    assert_eq!(received, expected);
}

fn exchange(source: &mut UnixStream, target: &mut UnixStream, frame: &[u8]) {
    source.write_all(frame).unwrap();
    receive(target, frame);
}
