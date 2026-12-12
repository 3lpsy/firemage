#![allow(unsafe_code)]
use super::{Registry, state::diagnostic};
use firemage_guest_control_protocol::{
    USB_PORT, USB_VERSION, UsbDataHello, UsbDataReady, read_frame, write_frame,
};
use std::{
    fs::File,
    io,
    os::fd::AsRawFd,
    sync::{Arc, atomic::Ordering},
};

pub(super) fn start(registry: Arc<Registry>) -> io::Result<()> {
    firemage_guest_workload::ensure_root()?;
    let listener = firemage_guest_session::listener::Listener::bind(USB_PORT, 4)?;
    registry.listening.store(true, Ordering::Release);
    let shared = registry.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("usb-listener".into())
        .spawn(move || {
            let connections = shared.clone();
            let result = listener.serve("usb-handoff", None, move |socket, _permit| {
                connection(socket, &connections)
            });
            shared.listening.store(false, Ordering::Release);
            if let Err(error) = result {
                eprintln!("USB data listener stopped: {}", diagnostic(error));
            }
        })
    {
        registry.listening.store(false, Ordering::Release);
        return Err(error);
    }
    Ok(())
}

fn connection(mut socket: File, registry: &Registry) -> io::Result<()> {
    timeout(&socket, 10)?;
    let hello: UsbDataHello = read_frame(&mut socket)?;
    registry.consume(&hello)?;
    let result = (|| {
        // Acknowledge before handing the socket to VHCI, which immediately starts sending USB/IP.
        write_frame(
            &mut socket,
            &UsbDataReady {
                version: USB_VERSION,
            },
        )?;
        timeout(&socket, 0)?;
        registry.attach(&hello, &socket)
    })();
    if let Err(error) = &result {
        registry.fail(&hello, error);
    }
    result
}

fn timeout(socket: &File, seconds: libc::time_t) -> io::Result<()> {
    let value = libc::timeval {
        tv_sec: seconds,
        tv_usec: 0,
    };
    for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&value as *const libc::timeval).cast(),
                std::mem::size_of_val(&value) as _,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
