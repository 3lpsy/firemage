#![allow(unsafe_code)]
use super::*;

#[test]
fn counters_survive_descriptor_and_writer_drop() -> Result<()> {
    let (reader, fd) = CounterReader::create()?;
    assert_eq!(reader.snapshot(), RawUsbCounters::default());
    assert_eq!(unsafe { libc::ftruncate(fd.as_raw_fd(), 0) }, -1);
    assert_eq!(
        unsafe { libc::ftruncate(fd.as_raw_fd(), (SIZE * 2) as i64) },
        -1
    );
    let writer = CounterWriter::open(fd)?;
    let expected = RawUsbCounters {
        bytes_to_host: 11,
        bytes_to_guest: 12,
        guest_frames: 13,
        host_frames: 14,
        submitted_transfers: 15,
        completed_transfers: 16,
        transfer_errors: 17,
        errors: 18,
    };
    writer.publish(&expected);
    drop(writer);
    assert_eq!(reader.snapshot(), expected);
    Ok(())
}

#[test]
fn untrusted_snapshots_cannot_lower_totals_or_erase_supervisor_errors() -> Result<()> {
    let (reader, fd) = CounterReader::create()?;
    let writer = CounterWriter::open(fd)?;
    let mut status = super::super::model::RawUsbWorkerStatus::default();
    status.fail("parent observer failed");
    let fields = writer.0.fields();
    for (index, field) in fields.iter().enumerate().take(7) {
        field.store(u64::MAX - index as u64, Ordering::Release);
    }
    status.counters.merge(&reader.snapshot());
    let highest = status.counters;
    writer.publish(&RawUsbCounters::default());
    status.counters.merge(&reader.snapshot());
    assert_eq!(status.counters, highest);
    assert_eq!(status.counters.errors, 1);
    assert_eq!(status.counters.bytes_to_host, u64::MAX);
    Ok(())
}

#[test]
fn counter_mapping_refuses_wrong_size_or_changeable_backing() -> Result<()> {
    for (size, seals) in [
        (SIZE, 0),
        (SIZE - 1, SEALS),
        (SIZE + 1, SEALS),
        (SIZE, SEALS & !libc::F_SEAL_SEAL),
    ] {
        let fd = unsafe {
            libc::memfd_create(
                c"invalid-counters".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        assert!(fd >= 0);
        let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        file.set_len(size as u64)?;
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) },
            0
        );
        assert!(CounterWriter::open(file.into()).is_err());
    }
    assert!(CounterWriter::open(File::open("/dev/null")?.into()).is_err());
    Ok(())
}
