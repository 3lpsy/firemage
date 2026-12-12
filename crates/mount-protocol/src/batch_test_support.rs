use crate::frame::*;
use crate::*;
use firemage_mount_sync::{
    BatchEntry, BatchInput, BatchOutcome, Endpoint, apply_batch_sequential, changed,
};
use firemage_mount_types::{Entry, EntryKind, Limits, Manifest, RelativePath};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};

pub fn entries(size: u64) -> Vec<BatchEntry> {
    ["one", "two"]
        .into_iter()
        .map(|name| BatchEntry {
            path: RelativePath::new(name.as_bytes()).unwrap(),
            desired: Entry {
                kind: EntryKind::File {
                    size,
                    digest: [0; 32],
                },
                mode: 0o644,
                xattrs: Default::default(),
                hardlink: None,
                modified_ns: None,
            },
        })
        .collect()
}
pub struct Input {
    pub bytes: Vec<u8>,
    pub after: Option<Box<dyn FnMut(usize)>>,
}
impl Input {
    pub fn new(size: usize) -> Self {
        Self {
            bytes: vec![42; size],
            after: None,
        }
    }
}
impl BatchInput for Input {
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        let entry = consume(&mut self.bytes.as_slice())?;
        if let Some(after) = &mut self.after {
            after(index);
        }
        Ok(entry)
    }
}
pub struct TestEndpoint {
    pub reject: bool,
}
impl Endpoint for TestEndpoint {
    fn scan(&mut self) -> io::Result<Manifest> {
        Ok(Default::default())
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        if self.reject {
            return Err(changed("concurrent file exists"));
        }
        io::copy(input, &mut io::sink())?;
        Ok(desired.clone())
    }
    fn apply_batch(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
    ) -> io::Result<BatchOutcome> {
        let mut result = apply_batch_sequential(self, entries, input)?;
        result.parent_flushes = Some(1);
        Ok(result)
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        unreachable!()
    }
}
pub fn running(
    reject: bool,
) -> (
    RemoteEndpoint<UnixStream>,
    std::thread::JoinHandle<io::Result<()>>,
) {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve_with_timeout(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(TestEndpoint { reject })),
            |_| Ok(false),
            socket_timeout,
        )
    });
    let remote = RemoteEndpoint::connect_with_timeout(
        client,
        "batch".into(),
        7,
        Limits::default(),
        socket_timeout,
    )
    .unwrap();
    (remote, thread)
}
pub fn hello(server: &mut UnixStream) {
    let _: Request = receive(server, 0, 7, MAX_CONTROL).unwrap();
    send(
        server,
        0,
        7,
        &Response::Hello {
            ordered_ignores: false,
            version: VERSION,
            epoch: 7,
            max_frame_bytes: MAX_CONTROL,
            identity: None,
        },
        MAX_CONTROL,
    )
    .unwrap();
}
pub fn payloads(server: &mut UnixStream) -> Vec<BatchEntry> {
    let request: Request = receive(server, 1, 7, MAX_CONTROL).unwrap();
    let Request::ApplyBatch { entries } = request else {
        panic!("expected batch");
    };
    for entry in &entries {
        let EntryKind::File { size, .. } = entry.desired.kind else {
            unreachable!()
        };
        let mut reader = ChunkReader {
            stream: &mut *server,
            id: 1,
            epoch: 7,
            pending: io::Cursor::new(vec![]),
            read: 0,
            limit: size,
            max_frame: MAX_CONTROL,
            ended: false,
        };
        io::copy(&mut reader, &mut io::sink()).unwrap();
        assert_eq!(reader.read, size);
    }
    entries
}
