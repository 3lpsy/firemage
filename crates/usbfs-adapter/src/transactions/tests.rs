#![allow(unsafe_code)]
use super::*;
use crate::{
    abi::{IsoPacket, IsoUrb, Urb},
    framing::{number, set},
};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Kernel {
    pointers: RefCell<Vec<usize>>,
    discarded: RefCell<Vec<usize>>,
    fail_at: Cell<Option<usize>>,
    discard_error: Cell<Option<i32>>,
}
impl UrbIo for Kernel {
    fn submit(&self, pointer: *mut libc::c_void) -> io::Result<()> {
        if self.fail_at.get() == Some(self.pointers.borrow().len()) {
            return Err(io::Error::from_raw_os_error(libc::ENOMEM));
        }
        self.pointers.borrow_mut().push(pointer as usize);
        Ok(())
    }
    fn discard(&self, pointer: *mut libc::c_void) -> io::Result<()> {
        self.discarded.borrow_mut().push(pointer as usize);
        self.discard_error
            .get()
            .map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
    }
}
fn request(sequence: u32, packets: usize, incoming: bool) -> Vec<u8> {
    let length = packets * 8;
    let mut frame = vec![0; 48 + if incoming { 0 } else { length }];
    for (offset, value) in [
        (0, 1),
        (4, sequence),
        (12, u32::from(incoming)),
        (16, 1),
        (20, 2),
        (24, length as u32),
        (28, 70),
        (32, packets as u32),
        (36, 4),
    ] {
        set(&mut frame, offset, value);
    }
    if !incoming {
        for (index, byte) in frame[48..].iter_mut().enumerate() {
            *byte = (index % 251) as u8;
        }
    }
    for packet in 0..packets {
        for value in [(packet * 8) as u32, 4, 0, 0] {
            frame.extend_from_slice(&value.to_be_bytes());
        }
    }
    frame
}
fn completed(pointer: usize, status: i32) {
    // This fake ioctl completes only addresses submitted by the test, matching REAP's writeback contract.
    let urb = unsafe { &mut *(pointer as *mut IsoUrb) };
    let mut actual = 0;
    for index in 0..urb.header.packets as usize {
        let packet = &mut urb.packets[index];
        packet.actual_length = if status == 0 { 2 } else { 0 };
        packet.status = status;
        if status == 0 {
            unsafe {
                std::ptr::write_bytes(urb.header.buffer.add(index * 4), 42, 2);
            }
        }
        actual += packet.actual_length;
    }
    urb.header.actual_length = actual as i32;
    urb.header.status = status;
}
#[test]
fn split_iso_reaps_out_of_order_and_compacts_input_once() {
    assert_eq!(std::mem::offset_of!(IsoUrb, packets), size_of::<Urb>());
    assert_eq!(size_of::<IsoPacket>(), 12);
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    assert!(
        transactions
            .submit(
                &kernel,
                &request(7, 257, true),
                TransferType::Isochronous,
                4
            )
            .unwrap()
            .is_none()
    );
    let pointers = kernel.pointers.borrow().clone();
    assert_eq!(pointers.len(), 3);
    for (index, pointer) in pointers.iter().enumerate() {
        let urb = unsafe { &*(*pointer as *const Urb) };
        assert_eq!(urb.packets, if index < 2 { 128 } else { 1 });
        assert_eq!(urb.start_frame, 70 + index as i32 * 128 * 4);
        completed(*pointer, 0);
    }
    assert!(transactions.reap(pointers[2]).unwrap().is_none());
    assert!(transactions.reap(pointers[0]).unwrap().is_none());
    let reply = transactions.reap(pointers[1]).unwrap().unwrap();
    assert_eq!(number(&reply, 24).unwrap(), 514);
    assert_eq!(number(&reply, 32).unwrap(), 257);
    assert_eq!(number(&reply, 28).unwrap(), 70);
    assert_eq!(&reply[48..562], vec![42; 514]);
    assert_eq!(number(&reply, 562 + 256 * 16).unwrap(), 256 * 8);
    assert!(transactions.pointers.is_empty() && transactions.groups.is_empty());
    assert_eq!(transactions.bytes, 0);
    assert!(transactions.reap(pointers[1]).is_err());
}
#[test]
fn partial_submit_failure_cancels_but_keeps_submitted_allocations_until_reap() {
    let kernel = Kernel::default();
    kernel.fail_at.set(Some(1));
    let mut transactions = Transactions::default();
    assert!(
        transactions
            .submit(
                &kernel,
                &request(8, 257, false),
                TransferType::Isochronous,
                4
            )
            .unwrap()
            .is_none()
    );
    let pointer = kernel.pointers.borrow()[0];
    assert_eq!(*kernel.discarded.borrow(), vec![pointer]);
    let urb = unsafe { &*(pointer as *const IsoUrb) };
    assert_eq!(
        unsafe { std::slice::from_raw_parts(urb.header.buffer, 4) },
        &[0, 1, 2, 3]
    );
    assert_eq!(
        unsafe { std::slice::from_raw_parts(urb.header.buffer.add(4), 4) },
        &[8, 9, 10, 11]
    );
    completed(pointer, -libc::ECONNRESET);
    let reply = transactions.reap(pointer).unwrap().unwrap();
    assert_eq!(number(&reply, 20).unwrap() as i32, -libc::ENOMEM);
    assert_eq!(number(&reply, 36).unwrap(), 257);
    assert_eq!(reply.len(), 48 + 257 * 16);
    assert_eq!(transactions.bytes, 0);
}
#[test]
fn unlink_waits_for_all_children_including_already_queued_completions() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    transactions
        .submit(
            &kernel,
            &request(9, 129, true),
            TransferType::Isochronous,
            4,
        )
        .unwrap();
    let pointers = kernel.pointers.borrow().clone();
    completed(pointers[0], 0);
    assert!(transactions.reap(pointers[0]).unwrap().is_none());
    kernel.discard_error.set(Some(libc::EINVAL));
    assert!(transactions.unlink(&kernel, 10, 9).unwrap().is_none());
    assert_eq!(*kernel.discarded.borrow(), vec![pointers[1]]);
    assert!(transactions.unlink(&kernel, 11, 9).is_err());
    completed(pointers[1], 0);
    let reply = transactions.reap(pointers[1]).unwrap().unwrap();
    assert_eq!(number(&reply, 0).unwrap(), 4);
    assert_eq!(number(&reply, 4).unwrap(), 10);
    assert_eq!(reply.len(), 48);
    assert!(transactions.groups.is_empty());
}
#[test]
fn malformed_completion_and_failed_discard_retain_all_live_ownership() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    transactions
        .submit(&kernel, &request(1, 1, true), TransferType::Isochronous, 4)
        .unwrap();
    let pointer = kernel.pointers.borrow()[0];
    assert!(transactions.reap(pointer + 1).is_err());
    assert_eq!(transactions.pointers.len(), 1);
    kernel.discard_error.set(Some(libc::EIO));
    assert!(transactions.unlink(&kernel, 2, 1).is_err());
    assert_eq!(transactions.pointers.len(), 1);
    completed(pointer, -libc::ECONNRESET);
    transactions.reap(pointer).unwrap();
}
#[test]
fn invalid_iso_and_zero_packet_submits_reply_without_entering_kernel() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    for packets in [0, 1] {
        let reply = transactions
            .submit(
                &kernel,
                &request(packets as u32, packets, true),
                TransferType::Isochronous,
                0,
            )
            .unwrap()
            .unwrap();
        assert_eq!(number(&reply, 20).unwrap() as i32, -libc::EINVAL);
        assert_eq!(number(&reply, 32).unwrap(), packets as u32);
    }
    assert!(kernel.pointers.borrow().is_empty());
}

#[test]
fn zero_length_count_cap_keeps_unlink_progress_and_reuses_retired_sequence() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    let mut frame = vec![0; 48];
    set(&mut frame, 12, 1);
    set(&mut frame, 16, 1);
    set(&mut frame, 36, 1);
    for sequence in 0..MAX_PENDING {
        set(&mut frame, 4, sequence as u32);
        assert!(
            transactions
                .submit(&kernel, &frame, TransferType::Interrupt, 1)
                .unwrap()
                .is_none()
        );
    }
    set(&mut frame, 4, MAX_PENDING as u32);
    assert!(
        transactions
            .submit(&kernel, &frame, TransferType::Interrupt, 1)
            .is_err()
    );
    assert!(transactions.unlink(&kernel, u32::MAX, 0).unwrap().is_none());
    let pointer = kernel.pointers.borrow()[0];
    let reply = transactions.reap(pointer).unwrap().unwrap();
    assert_eq!(number(&reply, 4).unwrap(), u32::MAX);
    set(&mut frame, 4, 0);
    assert!(
        transactions
            .submit(&kernel, &frame, TransferType::Interrupt, 1)
            .unwrap()
            .is_none()
    );
}

#[test]
fn byte_cap_and_bad_native_completion_fail_without_accepting_more_work() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    let mut frame = vec![0; 48];
    set(&mut frame, 12, 1);
    set(&mut frame, 16, 1);
    set(&mut frame, 24, 4 * 1024 * 1024);
    for sequence in 0..8 {
        set(&mut frame, 4, sequence);
        transactions
            .submit(&kernel, &frame, TransferType::Bulk, 0)
            .unwrap();
    }
    set(&mut frame, 4, 8);
    assert!(
        transactions
            .submit(&kernel, &frame, TransferType::Bulk, 0)
            .is_err()
    );
    assert_eq!(transactions.bytes, MAX_IN_FLIGHT_BYTES);
    let pointer = kernel.pointers.borrow()[0];
    unsafe {
        (*(pointer as *mut Urb)).actual_length = 4 * 1024 * 1024 + 1;
    }
    assert!(transactions.reap(pointer).is_err());
    assert_eq!(transactions.groups.len(), 7);
}

#[test]
fn mismatched_wire_interval_returns_error_without_retiming_or_submitting() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    let reply = transactions
        .submit(&kernel, &request(1, 1, true), TransferType::Isochronous, 1)
        .unwrap()
        .unwrap();
    assert_eq!(number(&reply, 20).unwrap() as i32, -libc::EOPNOTSUPP);
    assert!(kernel.pointers.borrow().is_empty());
}

#[test]
fn interrupt_polling_must_match_the_kernel_interval_before_submission() {
    let kernel = Kernel::default();
    let mut transactions = Transactions::default();
    let mut frame = vec![0; 48];
    set(&mut frame, 4, 1);
    set(&mut frame, 12, 1);
    set(&mut frame, 16, 1);
    set(&mut frame, 36, 4);
    for (interval, error) in [(0, libc::EINVAL), (8, libc::EOPNOTSUPP)] {
        let reply = transactions
            .submit(&kernel, &frame, TransferType::Interrupt, interval)
            .unwrap()
            .unwrap();
        assert_eq!(number(&reply, 20).unwrap() as i32, -error);
        assert!(kernel.pointers.borrow().is_empty());
    }
    assert!(
        transactions
            .submit(&kernel, &frame, TransferType::Interrupt, 4)
            .unwrap()
            .is_none()
    );
    assert_eq!(kernel.pointers.borrow().len(), 1);
}
