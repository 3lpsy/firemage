use super::*;

fn operation() -> SyncOperation {
    SyncOperation {
        run_token: "11111111-1111-4111-8111-111111111111".into(),
        binding_generation: 7,
        operation_id: "22222222-2222-4222-8222-222222222222".into(),
    }
}

#[test]
fn operation_and_flush_tokens_are_bounded_canonical_identities() {
    let mut value = operation();
    value.ensure_valid().unwrap();
    value.binding_generation = 0;
    assert!(value.ensure_valid().is_err());
    for token in [
        "",
        "00000000-0000-0000-0000-000000000000",
        "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
        "11111111111141118111111111111111",
        "11111111-1111-4111-8111-11111111111z",
    ] {
        let mut value = operation();
        value.run_token = token.into();
        assert!(value.ensure_valid().is_err());
        value = operation();
        value.operation_id = token.into();
        assert!(value.ensure_valid().is_err());
        let ticket = SyncTicket {
            operation: operation(),
            captured_flush_token: Some(token.into()),
        };
        assert!(ticket.ensure_valid().is_err());
    }
    let ticket = SyncTicket {
        operation: operation(),
        captured_flush_token: Some("33333333-3333-4333-8333-333333333333".into()),
    };
    ticket.ensure_valid().unwrap();
    let encoded = serde_json::to_vec(&ticket).unwrap();
    assert_eq!(
        serde_json::from_slice::<SyncTicket>(&encoded).unwrap(),
        ticket
    );
}
