use super::{
    Registry, ports,
    state::{Entry, HANDOFF_TTL},
};
use firemage_guest_control_protocol::{
    USB_VERSION, UsbAttachmentState, UsbDataHello, UsbPrepare, UsbSpeed, UsbToken,
};
use std::time::Instant;
use uuid::Uuid;

fn prepare() -> UsbPrepare {
    UsbPrepare {
        attachment: Uuid::from_u128(1),
        generation: 2,
        devid: 0x10002,
        speed: UsbSpeed::High,
        token: UsbToken::try_from("ab".repeat(32)).unwrap(),
    }
}

#[test]
fn kernel_ports_keep_global_numbers_and_speed_families() {
    let ports = ports::parse("hub port sta spd dev sockfd local_busid\nhs 0016 004 000 00000000 000000 0-0\nss 0024 006 006 00010002 000033 2-1\n").unwrap();
    assert!(ports[&16].is_compatible(UsbSpeed::High));
    assert!(!ports[&16].is_compatible(UsbSpeed::SuperPlus));
    assert!(ports[&24].is_compatible(UsbSpeed::SuperPlus));
    assert_eq!(ports[&24].devid, 0x10002);
    assert!(ports::parse("wrong header\n").is_err());
    assert!(
        ports::parse(
            "hub port sta spd dev sockfd local_busid\nhs 0 4 0 0 0 0-0\nss 0 4 0 0 0 0-0\n"
        )
        .is_err()
    );
}

#[test]
fn handoff_tokens_are_single_use_generation_bound_and_expire() {
    let registry = Registry::unavailable();
    let request = prepare();
    let hello = UsbDataHello {
        version: USB_VERSION,
        attachment: request.attachment,
        generation: request.generation,
        token: request.token.clone(),
    };
    registry.lock().unwrap().entries.insert(
        request.attachment,
        Entry {
            request,
            port: 0,
            state: UsbAttachmentState::Prepared,
            consumed: false,
            expires: Some(Instant::now() + HANDOFF_TTL),
            error: None,
        },
    );
    let mut invalid = hello.clone();
    invalid.generation += 1;
    assert!(registry.consume(&invalid).is_err());
    invalid.generation = hello.generation;
    invalid.token = UsbToken::try_from("aa".repeat(32)).unwrap();
    assert!(registry.consume(&invalid).is_err());
    registry.consume(&hello).unwrap();
    assert!(registry.consume(&hello).is_err());
    assert!(
        registry
            .detach(hello.attachment, hello.generation + 1)
            .is_err()
    );
    registry
        .lock()
        .unwrap()
        .expire(Instant::now() + HANDOFF_TTL);
    assert!(registry.consume(&hello).is_err());
    assert!(registry.lock().unwrap().entries.is_empty());
}

#[test]
fn detach_cancels_a_consumed_handoff_before_kernel_attachment() {
    let registry = Registry::unavailable();
    let request = prepare();
    let hello = UsbDataHello {
        version: USB_VERSION,
        attachment: request.attachment,
        generation: request.generation,
        token: request.token.clone(),
    };
    registry.lock().unwrap().entries.insert(
        request.attachment,
        Entry {
            request,
            port: 0,
            state: UsbAttachmentState::Prepared,
            consumed: false,
            expires: Some(Instant::now() + HANDOFF_TTL),
            error: None,
        },
    );
    registry.consume(&hello).unwrap();
    registry.detach(hello.attachment, hello.generation).unwrap();
    assert!(registry.consume(&hello).is_err());
    registry.detach(hello.attachment, hello.generation).unwrap();
}

#[test]
fn a_failed_old_handoff_cannot_poison_a_replacement_token() {
    let registry = Registry::unavailable();
    let mut request = prepare();
    let mut hello = UsbDataHello {
        version: USB_VERSION,
        attachment: request.attachment,
        generation: request.generation,
        token: request.token.clone(),
    };
    request.token = UsbToken::try_from("cd".repeat(32)).unwrap();
    registry.lock().unwrap().entries.insert(
        request.attachment,
        Entry {
            request: request.clone(),
            port: 0,
            state: UsbAttachmentState::Prepared,
            consumed: false,
            expires: Some(Instant::now() + HANDOFF_TTL),
            error: None,
        },
    );
    registry.fail(&hello, &std::io::Error::other("old connection closed"));
    hello.token = request.token;
    registry.consume(&hello).unwrap();
    assert!(
        registry.lock().unwrap().entries[&hello.attachment]
            .error
            .is_none()
    );
}

mod topology;
