use depot_core::{DomainError, Timestamp};
use depot_orders::state::{allowed_transitions, can_transition, OrderState, OrderStateMachine, OrderTransition};

#[test]
fn test_order_state_codes_and_parse() {
    for state in OrderState::ALL {
        let code = state.code();
        let parsed = OrderState::parse(code).unwrap();
        assert_eq!(parsed, state);
    }
    assert!(OrderState::parse("unknown").is_err());
    assert_eq!(OrderState::parse("canceled").unwrap(), OrderState::Cancelled);
}

#[test]
fn test_allowed_transitions_table() {
    assert_eq!(
        allowed_transitions(OrderState::Draft),
        &[OrderState::Placed, OrderState::Cancelled]
    );
    assert_eq!(
        allowed_transitions(OrderState::Placed),
        &[OrderState::Paid, OrderState::Cancelled]
    );
    assert_eq!(
        allowed_transitions(OrderState::Paid),
        &[OrderState::Picking, OrderState::Cancelled, OrderState::Refunded]
    );
    assert_eq!(
        allowed_transitions(OrderState::Picking),
        &[OrderState::Packed, OrderState::Cancelled]
    );
    assert_eq!(
        allowed_transitions(OrderState::Packed),
        &[OrderState::Shipped, OrderState::Cancelled]
    );
    assert_eq!(
        allowed_transitions(OrderState::Shipped),
        &[OrderState::Delivered, OrderState::Returned]
    );
    assert_eq!(allowed_transitions(OrderState::Delivered), &[OrderState::Returned]);
    assert_eq!(allowed_transitions(OrderState::Returned), &[OrderState::Refunded]);
    assert!(allowed_transitions(OrderState::Cancelled).is_empty());
    assert!(allowed_transitions(OrderState::Refunded).is_empty());
}

#[test]
fn test_can_transition() {
    assert!(can_transition(OrderState::Draft, OrderState::Placed));
    assert!(!can_transition(OrderState::Draft, OrderState::Shipped));
    assert!(!can_transition(OrderState::Cancelled, OrderState::Draft));
}

#[test]
fn test_transition_creation_validates() {
    let tr = OrderTransition::new(
        OrderState::Draft,
        OrderState::Placed,
        Timestamp::from_millis(100),
        "customer checkout",
    )
    .unwrap();
    assert_eq!(tr.from, OrderState::Draft);
    assert_eq!(tr.to, OrderState::Placed);

    let bad = OrderTransition::new(
        OrderState::Draft,
        OrderState::Delivered,
        Timestamp::from_millis(100),
        "nope",
    );
    assert!(matches!(bad, Err(DomainError::InvalidTransition { .. })));

    let empty_reason = OrderTransition::new(
        OrderState::Draft,
        OrderState::Placed,
        Timestamp::from_millis(100),
        "   ",
    );
    assert!(matches!(empty_reason, Err(DomainError::Invalid { .. })));
}

#[test]
fn test_state_machine_happy_path() {
    let mut sm = OrderStateMachine::new_draft();
    assert_eq!(sm.state(), OrderState::Draft);
    sm.transition(OrderState::Placed, Timestamp::from_millis(1), "placed")
        .unwrap();
    sm.transition(OrderState::Paid, Timestamp::from_millis(2), "paid")
        .unwrap();
    sm.transition(OrderState::Picking, Timestamp::from_millis(3), "picking")
        .unwrap();
    sm.transition(OrderState::Packed, Timestamp::from_millis(4), "packed")
        .unwrap();
    sm.transition(OrderState::Shipped, Timestamp::from_millis(5), "shipped")
        .unwrap();
    sm.transition(OrderState::Delivered, Timestamp::from_millis(6), "delivered")
        .unwrap();
    assert_eq!(sm.state(), OrderState::Delivered);
    assert_eq!(sm.history().len(), 6);
    assert_eq!(sm.last_transition_at(), Some(Timestamp::from_millis(6)));
}

#[test]
fn test_state_machine_invalid_transition() {
    let mut sm = OrderStateMachine::new_draft();
    let err = sm
        .transition(OrderState::Delivered, Timestamp::from_millis(1), "skip")
        .unwrap_err();
    assert!(matches!(err, DomainError::InvalidTransition { .. }));
    assert_eq!(sm.state(), OrderState::Draft);
    assert!(sm.history().is_empty());
}

#[test]
fn test_state_machine_restore_validates_continuity() {
    let history = vec![
        OrderTransition::new(OrderState::Draft, OrderState::Placed, Timestamp::from_millis(1), "a").unwrap(),
        OrderTransition::new(OrderState::Placed, OrderState::Paid, Timestamp::from_millis(2), "b").unwrap(),
    ];
    let sm = OrderStateMachine::restore(OrderState::Paid, history).unwrap();
    assert_eq!(sm.state(), OrderState::Paid);
    assert_eq!(sm.history().len(), 2);

    let bad_history = vec![
        OrderTransition::new(OrderState::Draft, OrderState::Placed, Timestamp::from_millis(1), "a").unwrap(),
        OrderTransition::new(OrderState::Draft, OrderState::Cancelled, Timestamp::from_millis(2), "bad").unwrap(),
    ];
    let err = OrderStateMachine::restore(OrderState::Cancelled, bad_history).unwrap_err();
    assert!(matches!(err, DomainError::Invalid { .. }));
}

#[test]
fn test_terminal_and_open_flags() {
    assert!(OrderState::Cancelled.is_terminal());
    assert!(OrderState::Refunded.is_terminal());
    assert!(!OrderState::Delivered.is_terminal());
    assert!(OrderState::Draft.is_open());
    assert!(!OrderState::Delivered.is_open());
    assert!(OrderState::Delivered.is_fulfilled());
}