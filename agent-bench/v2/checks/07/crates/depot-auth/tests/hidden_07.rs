use depot_auth::{check_permit, Permission, Rbac, Role};

#[test]
fn explicit_deny_overrides_wildcard_allow_inherited_from_parent_role() {
    let mut rbac = Rbac::new();

    let mut base = Role::new("base").unwrap();
    base.add_permission(Permission::new("orders:*").unwrap());
    rbac.upsert_role(base);

    let mut agent = Role::new("agent").unwrap();
    agent.add_parent("base").unwrap();
    rbac.upsert_role(agent);

    let roles = vec!["agent".to_string()];
    let denies = vec![Permission::new("orders:refund").unwrap()];

    let refund = check_permit(&rbac, &roles, &denies, "orders:refund").unwrap();
    assert!(
        !refund.allowed,
        "explicit deny on orders:refund must override inherited orders:* allow"
    );
    assert_eq!(refund.matched_permission.as_deref(), Some("orders:refund"));

    let read = check_permit(&rbac, &roles, &denies, "orders:read").unwrap();
    assert!(read.allowed, "other orders actions should still be allowed");
}

#[test]
fn explicit_deny_overrides_wildcard_allow_inherited_through_chain() {
    let mut rbac = Rbac::new();

    let mut root = Role::new("root").unwrap();
    root.add_permission(Permission::new("inventory:*").unwrap());
    rbac.upsert_role(root);

    let mut mid = Role::new("mid").unwrap();
    mid.add_parent("root").unwrap();
    rbac.upsert_role(mid);

    let mut leaf = Role::new("leaf").unwrap();
    leaf.add_parent("mid").unwrap();
    rbac.upsert_role(leaf);

    let roles = vec!["leaf".to_string()];
    let denies = vec![Permission::new("inventory:adjust").unwrap()];

    let decision = check_permit(&rbac, &roles, &denies, "inventory:adjust").unwrap();
    assert!(
        !decision.allowed,
        "explicit deny must override wildcard allow inherited through a role chain"
    );

    let allowed = check_permit(&rbac, &roles, &denies, "inventory:read").unwrap();
    assert!(allowed.allowed);
}
