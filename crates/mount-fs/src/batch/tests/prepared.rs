use super::*;

#[test]
fn file_flush_failure_or_version_change_never_publishes_a_file() {
    for failure in ["eio", "same-inode", "slot-swap", "cancel"] {
        let root = tempfile::tempdir().unwrap();
        let (mut endpoint, context) = endpoint(root.path());
        let result = endpoint.apply_entries_with_hooks(
            &entries(),
            &mut Input(payload),
            &|index, fd| {
                sys::sync(fd)?;
                if index == 1 {
                    let stage = scratch(&root.path().join("parent")).remove(0);
                    match failure {
                        "eio" => return Err(io::Error::from_raw_os_error(libc::EIO)),
                        "same-inode" => std::fs::write(stage.join("slot-00"), b"evil")?,
                        "slot-swap" => {
                            std::fs::remove_file(stage.join("slot-00"))?;
                            std::fs::write(stage.join("slot-00"), b"evil")?;
                        }
                        "cancel" => context.cancel(),
                        _ => unreachable!(),
                    }
                }
                Ok(())
            },
            &mut |_| Ok(()),
            |_| panic!("failed preparation reached parent ACK barrier"),
        );
        assert!(result.is_err(), "{failure}");
        assert!(!root.path().join("parent/one").exists());
        assert!(!root.path().join("parent/two").exists());
        assert_eq!(
            context
                .activity()
                .unwrap()
                .metrics
                .destination_batch_operations,
            0
        );
        if failure == "slot-swap" {
            let stages = scratch(&root.path().join("parent"));
            assert_eq!(stages.len(), 1);
            assert_eq!(std::fs::read(stages[0].join("slot-00")).unwrap(), b"evil");
        } else {
            assert!(scratch(&root.path().join("parent")).is_empty());
        }
    }
}

#[test]
fn publication_interruption_keeps_only_complete_prefix_without_ack() {
    for failure in ["cancel", "competing", "same-inode"] {
        let root = tempfile::tempdir().unwrap();
        let (mut endpoint, context) = endpoint(root.path());
        let result = endpoint.apply_entries_with_hooks(
            &entries(),
            &mut Input(payload),
            &|_, fd| sys::sync(fd),
            &mut |index| {
                if index == 1 {
                    assert_eq!(std::fs::read(root.path().join("parent/one"))?, b"data");
                    match failure {
                        "cancel" => context.cancel(),
                        "competing" => std::fs::write(root.path().join("parent/two"), b"user")?,
                        "same-inode" => {
                            let stage = scratch(&root.path().join("parent")).remove(0);
                            std::fs::write(stage.join("slot-01"), b"evil")?;
                        }
                        _ => unreachable!(),
                    }
                }
                Ok(())
            },
            |_| panic!("interrupted publication reached ACK barrier"),
        );
        assert!(result.is_err());
        assert_eq!(
            std::fs::read(root.path().join("parent/one")).unwrap(),
            b"data"
        );
        if failure == "competing" {
            assert_eq!(
                std::fs::read(root.path().join("parent/two")).unwrap(),
                b"user"
            );
        } else {
            assert!(!root.path().join("parent/two").exists());
        }
        assert!(scratch(&root.path().join("parent")).is_empty());
        assert_eq!(
            context
                .activity()
                .unwrap()
                .metrics
                .destination_batch_operations,
            0
        );
    }
}

#[test]
fn mutation_during_an_earlier_input_callback_is_detected_before_flush() {
    let root = tempfile::tempdir().unwrap();
    let (mut endpoint, _) = endpoint(root.path());
    let changed_file_flushed = std::sync::atomic::AtomicBool::new(false);
    let mut input = Input(
        |index, consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>| {
            let result = consume(&mut &b"data"[..])?;
            if index == 1 {
                let stage = scratch(&root.path().join("parent")).remove(0);
                std::fs::write(stage.join("slot-00"), b"evil")?;
            }
            Ok(result)
        },
    );
    assert!(
        endpoint
            .apply_entries_with_hooks(
                &entries(),
                &mut input,
                &|index, fd| {
                    if index == 0 {
                        changed_file_flushed.store(true, Ordering::SeqCst);
                    }
                    sys::sync(fd)
                },
                &mut |_| Ok(()),
                |_| panic!("changed prepared file was acknowledged")
            )
            .is_err()
    );
    assert!(!changed_file_flushed.load(Ordering::SeqCst));
    assert!(
        std::fs::read_dir(root.path().join("parent"))
            .unwrap()
            .next()
            .is_none()
    );
}
