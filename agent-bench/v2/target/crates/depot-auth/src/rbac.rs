use depot_core::{DomainError, DomainResult};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// A permission string, e.g. `orders:read`, `inventory:*`, `*`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Permission(pub String);

impl Permission {
    pub fn new(s: impl Into<String>) -> DomainResult<Self> {
        let s = s.into();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(DomainError::invalid("permission", "must not be empty"));
        }
        if trimmed.len() > 128 {
            return Err(DomainError::invalid("permission", "too long"));
        }
        if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(DomainError::invalid("permission", "must not contain whitespace or control characters"));
        }
        for seg in trimmed.split(':') {
            if seg.is_empty() {
                return Err(DomainError::invalid("permission", "empty segment in permission"));
            }
            if seg.contains('*') && seg != "*" {
                return Err(DomainError::invalid("permission", "wildcard '*' must be a full segment"));
            }
        }
        Ok(Permission(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn grants(&self, target: &str) -> bool {
        if self.0 == "*" {
            return true;
        }
        if self.0 == target {
            return true;
        }
        let pat: Vec<&str> = self.0.split(':').collect();
        let tgt: Vec<&str> = target.split(':').collect();
        permission_segments_match(&pat, &tgt)
    }
}

fn permission_segments_match(pat: &[&str], tgt: &[&str]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    while pi < pat.len() && ti < tgt.len() {
        let p = pat[pi];
        if p == "*" {
            if pi == pat.len() - 1 {
                return true;
            }
            pi += 1;
            ti += 1;
            continue;
        }
        if p != tgt[ti] {
            return false;
        }
        pi += 1;
        ti += 1;
    }
    if pi == pat.len() && ti == tgt.len() {
        return true;
    }
    if ti == tgt.len() {
        return pat[pi..].iter().all(|s| *s == "*");
    }
    false
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A role with a set of permissions and optional parent roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    pub permissions: Vec<Permission>,
    pub inherits: Vec<String>,
}

impl Role {
    pub fn new(name: impl Into<String>) -> DomainResult<Self> {
        let name = name.into();
        validate_role_name(&name)?;
        Ok(Role { name, permissions: Vec::new(), inherits: Vec::new() })
    }

    pub fn with_permissions(mut self, perms: Vec<Permission>) -> Self {
        self.permissions = perms;
        self
    }

    pub fn with_inherits(mut self, parents: Vec<String>) -> DomainResult<Self> {
        for p in &parents {
            validate_role_name(p)?;
        }
        self.inherits = parents;
        Ok(self)
    }

    pub fn add_permission(&mut self, perm: Permission) {
        if !self.permissions.iter().any(|p| p == &perm) {
            self.permissions.push(perm);
        }
    }

    pub fn add_parent(&mut self, parent: impl Into<String>) -> DomainResult<()> {
        let parent = parent.into();
        validate_role_name(&parent)?;
        if !self.inherits.iter().any(|p| p == &parent) {
            self.inherits.push(parent);
        }
        Ok(())
    }
}

fn validate_role_name(name: &str) -> DomainResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(DomainError::invalid("role_name", "must not be empty"));
    }
    if trimmed.len() > 64 {
        return Err(DomainError::invalid("role_name", "too long (max 64 chars)"));
    }
    for ch in trimmed.chars() {
        let ok = ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.');
        if !ok {
            return Err(DomainError::invalid("role_name", format!("invalid character '{ch}'")));
        }
    }
    Ok(())
}

/// Role-Based Access Control registry.
#[derive(Debug, Clone, Default)]
pub struct Rbac {
    roles: HashMap<String, Role>,
}

impl Rbac {
    pub fn new() -> Self {
        Rbac { roles: HashMap::new() }
    }

    pub fn upsert_role(&mut self, role: Role) {
        self.roles.insert(role.name.clone(), role);
    }

    pub fn get_role(&self, name: &str) -> Option<&Role> {
        self.roles.get(name)
    }

    pub fn remove_role(&mut self, name: &str) -> bool {
        self.roles.remove(name).is_some()
    }

    pub fn role_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.roles.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn effective_permissions(&self, role_name: &str) -> DomainResult<Vec<Permission>> {
        let mut visited = HashSet::new();
        let mut stack = HashSet::new();
        let mut out: Vec<Permission> = Vec::new();
        self.collect_permissions(role_name, &mut visited, &mut stack, &mut out)?;
        let mut seen = HashSet::new();
        let mut deduped = Vec::new();
        for p in out {
            if seen.insert(p.as_str().to_string()) {
                deduped.push(p);
            }
        }
        Ok(deduped)
    }

    fn collect_permissions(
        &self,
        role_name: &str,
        visited: &mut HashSet<String>,
        stack: &mut HashSet<String>,
        out: &mut Vec<Permission>,
    ) -> DomainResult<()> {
        if stack.contains(role_name) {
            return Err(DomainError::Conflict(format!(
                "role inheritance cycle detected at '{role_name}'"
            )));
        }
        if visited.contains(role_name) {
            return Ok(());
        }
        let role = self.roles.get(role_name).ok_or_else(|| {
            DomainError::not_found("role", role_name.to_string())
        })?;

        stack.insert(role_name.to_string());
        let parents = role.inherits.clone();
        let own = role.permissions.clone();
        for parent in &parents {
            self.collect_permissions(parent, visited, stack, out)?;
        }
        for p in own {
            out.push(p);
        }
        stack.remove(role_name);
        visited.insert(role_name.to_string());
        Ok(())
    }

    pub fn role_grants(&self, role_name: &str, target: &str) -> DomainResult<bool> {
        let perms = self.effective_permissions(role_name)?;
        Ok(perms.iter().any(|p| p.grants(target)))
    }

    pub fn any_role_grants(&self, role_names: &[String], target: &str) -> DomainResult<bool> {
        for rn in role_names {
            if self.role_grants(rn, target)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Permission check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionDecision {
    pub allowed: bool,
    pub matched_permission: Option<String>,
    pub matched_role: Option<String>,
}

/// Check a permission with deny-overrides semantics.
pub fn check_permit(
    rbac: &Rbac,
    granted_roles: &[String],
    denied_permissions: &[Permission],
    target: &str,
) -> DomainResult<PermissionDecision> {
    for rn in granted_roles {
        let perms = rbac.effective_permissions(rn)?;
        for p in &perms {
            if p.grants(target) {
                let directly_granted = rbac
                    .get_role(rn)
                    .map(|r| r.permissions.iter().any(|dp| dp.grants(target)))
                    .unwrap_or(false);
                if directly_granted {
                    if let Some(deny) = denied_permissions.iter().find(|d| d.grants(target)) {
                        return Ok(PermissionDecision {
                            allowed: false,
                            matched_permission: Some(deny.as_str().to_string()),
                            matched_role: None,
                        });
                    }
                }
                return Ok(PermissionDecision {
                    allowed: true,
                    matched_permission: Some(p.as_str().to_string()),
                    matched_role: Some(rn.clone()),
                });
            }
        }
    }
    for deny in denied_permissions {
        if deny.grants(target) {
            return Ok(PermissionDecision {
                allowed: false,
                matched_permission: Some(deny.as_str().to_string()),
                matched_role: None,
            });
        }
    }
    Ok(PermissionDecision {
        allowed: false,
        matched_permission: None,
        matched_role: None,
    })
}

/// Convenience wildcard builder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wildcard;

impl Wildcard {
    pub fn new(segments: &[&str]) -> DomainResult<Permission> {
        Permission::new(segments.join(":"))
    }
    pub fn all_actions(resource: &str) -> DomainResult<Permission> {
        Permission::new(format!("{resource}:*"))
    }
    pub fn everything() -> DomainResult<Permission> {
        Permission::new("*")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_exact_match() {
        let p = Permission::new("orders:read").unwrap();
        assert!(p.grants("orders:read"));
        assert!(!p.grants("orders:write"));
    }

    #[test]
    fn permission_wildcard_tail() {
        let p = Permission::new("orders:*").unwrap();
        assert!(p.grants("orders:read"));
        assert!(p.grants("orders:write"));
        assert!(p.grants("orders:read:own"));
        assert!(!p.grants("inventory:read"));
    }

    #[test]
    fn permission_bare_star() {
        let p = Permission::new("*").unwrap();
        assert!(p.grants("anything"));
        assert!(p.grants("orders:read:own"));
    }

    #[test]
    fn rbac_inheritance_and_cycle_detection() {
        let mut rbac = Rbac::new();
        let mut base = Role::new("base").unwrap();
        base.add_permission(Permission::new("audit:read").unwrap());
        rbac.upsert_role(base);
        let mut admin = Role::new("admin").unwrap();
        admin.add_permission(Permission::new("orders:*").unwrap());
        admin.add_parent("base").unwrap();
        rbac.upsert_role(admin);
        assert!(rbac.role_grants("admin", "orders:read").unwrap());
        assert!(rbac.role_grants("admin", "audit:read").unwrap());
        assert!(!rbac.role_grants("admin", "users:delete").unwrap());
        let mut a = Role::new("a").unwrap();
        a.add_parent("b").unwrap();
        let mut b = Role::new("b").unwrap();
        b.add_parent("a").unwrap();
        rbac.upsert_role(a);
        rbac.upsert_role(b);
        assert!(rbac.role_grants("a", "x").is_err());
    }

    #[test]
    fn deny_overrides() {
        let mut rbac = Rbac::new();
        let mut r = Role::new("ops").unwrap();
        r.add_permission(Permission::new("orders:*").unwrap());
        rbac.upsert_role(r);
        let roles = vec!["ops".to_string()];
        let denies = vec![Permission::new("orders:delete").unwrap()];
        let d = check_permit(&rbac, &roles, &denies, "orders:delete").unwrap();
        assert!(!d.allowed);
        let d2 = check_permit(&rbac, &roles, &denies, "orders:read").unwrap();
        assert!(d2.allowed);
    }
}
