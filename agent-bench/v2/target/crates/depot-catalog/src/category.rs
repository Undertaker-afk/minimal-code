//! Hierarchical category tree with parent/child links, materialized paths, and cycle-safe moves.

use crate::{DomainError, DomainResult, Timestamp};
use std::collections::HashMap;
use std::fmt;

/// A unique identifier for a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CategoryId(pub usize);

impl CategoryId {
    pub fn new(index: usize) -> Self {
        CategoryId(index)
    }
}

impl fmt::Display for CategoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cat-{}", self.0)
    }
}

/// A category in the hierarchical tree.
#[derive(Debug, Clone)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub parent: Option<CategoryId>,
    pub children: Vec<CategoryId>,
    pub depth: usize,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Category {
    pub fn new(
        id: CategoryId,
        name: impl Into<String>,
        parent: Option<CategoryId>,
        now: Timestamp,
    ) -> DomainResult<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("name", "must not be empty"));
        }
        Ok(Category {
            id,
            name,
            parent,
            children: Vec::new(),
            depth: 0,
            created_at: now,
            updated_at: now,
        })
    }
}

/// A materialized, immutable path from root to a category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryPath(Vec<CategoryId>);

impl CategoryPath {
    pub fn new(ids: Vec<CategoryId>) -> Self {
        CategoryPath(ids)
    }

    pub fn as_slice(&self) -> &[CategoryId] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, id: CategoryId) -> bool {
        self.0.contains(&id)
    }

    pub fn root(&self) -> Option<CategoryId> {
        self.0.first().copied()
    }

    pub fn leaf(&self) -> Option<CategoryId> {
        self.0.last().copied()
    }

    pub fn depth(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    pub fn is_descendant_of(&self, potential_ancestor: CategoryId) -> bool {
        self.0.iter().any(|&c| c == potential_ancestor)
    }

    pub fn is_ancestor_of(&self, potential_descendant: &CategoryPath) -> bool {
        if self.0.len() > potential_descendant.0.len() {
            return false;
        }
        potential_descendant.0[..self.0.len()] == self.0[..]
    }
}

impl fmt::Display for CategoryPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, cid) in self.0.iter().enumerate() {
            if i > 0 {
                write!(f, " > ")?;
            }
            write!(f, "{cid}")?;
        }
        Ok(())
    }
}

/// A mutable category tree that owns all categories and guarantees cycle-free structure.
#[derive(Debug, Default)]
pub struct CategoryTree {
    categories: HashMap<CategoryId, Category>,
}

impl CategoryTree {
    pub fn new() -> Self {
        Self {
            categories: HashMap::new(),
        }
    }

    pub fn insert(&mut self, mut category: Category) -> DomainResult<()> {
        let cid = category.id;
        if self.categories.contains_key(&cid) {
            return Err(DomainError::invalid(
                "category",
                format!("category {cid} already exists"),
            ));
        }
        if let Some(parent) = category.parent {
            if !self.categories.contains_key(&parent) {
                return Err(DomainError::not_found("Category", parent.to_string()));
            }
            if self.would_create_cycle(cid, parent) {
                return Err(DomainError::invalid(
                    "parent",
                    "setting this parent would create a cycle",
                ));
            }
        }
        // Clear children - tree owns structure
        category.children.clear();
        self.categories.insert(cid, category);
        if let Some(parent) = self.categories.get(&cid).and_then(|c| c.parent) {
            if let Some(p) = self.categories.get_mut(&parent) {
                if !p.children.contains(&cid) {
                    p.children.push(cid);
                }
            }
        }
        self.recalculate_depths();
        Ok(())
    }

    fn would_create_cycle(&self, new_child: CategoryId, new_parent: CategoryId) -> bool {
        let mut current = Some(new_parent);
        while let Some(cp) = current {
            if cp == new_child {
                return true;
            }
            current = self.categories.get(&cp).and_then(|c| c.parent);
        }
        false
    }

    fn recalculate_depths(&mut self) {
        fn depth_of(
            cid: CategoryId,
            categories: &HashMap<CategoryId, Category>,
            memo: &mut HashMap<CategoryId, usize>,
        ) -> usize {
            if let Some(&d) = memo.get(&cid) {
                return d;
            }
            let parent = categories.get(&cid).and_then(|c| c.parent);
            let d = match parent {
                Some(pid) => depth_of(pid, categories, memo) + 1,
                None => 0,
            };
            memo.insert(cid, d);
            d
        }

        let keys: Vec<CategoryId> = self.categories.keys().copied().collect();
        let mut memo = HashMap::new();
        for cid in &keys {
            depth_of(*cid, &self.categories, &mut memo);
        }
        for (cid, d) in memo {
            if let Some(cat) = self.categories.get_mut(&cid) {
                cat.depth = d;
            }
        }
    }

    pub fn get(&self, id: CategoryId) -> Option<&Category> {
        self.categories.get(&id)
    }

    pub fn get_mut(&mut self, id: CategoryId) -> Option<&mut Category> {
        self.categories.get_mut(&id)
    }

    pub fn contains(&self, id: CategoryId) -> bool {
        self.categories.contains_key(&id)
    }

    pub fn total_count(&self) -> usize {
        self.categories.len()
    }

    pub fn all_ids(&self) -> Vec<CategoryId> {
        let mut ids: Vec<CategoryId> = self.categories.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub fn children_of(&self, id: CategoryId) -> Vec<CategoryId> {
        self.categories
            .get(&id)
            .map(|c| c.children.clone())
            .unwrap_or_default()
    }

    pub fn path_to_root(&self, id: CategoryId) -> DomainResult<CategoryPath> {
        if !self.categories.contains_key(&id) {
            return Err(DomainError::not_found("Category", id.to_string()));
        }
        let mut path = Vec::new();
        let mut current = Some(id);
        let mut seen = 0usize;
        while let Some(cid) = current {
            if seen > self.categories.len() {
                return Err(DomainError::Conflict("cycle detected in category tree".to_string()));
            }
            seen += 1;
            path.push(cid);
            current = self.categories.get(&cid).and_then(|c| c.parent);
        }
        path.reverse();
        Ok(CategoryPath(path))
    }

    /// Move a category to a new parent. `new_parent = None` makes it a root.
    pub fn move_category(
        &mut self,
        id: CategoryId,
        new_parent: Option<CategoryId>,
        now: Timestamp,
    ) -> DomainResult<()> {
        if !self.categories.contains_key(&id) {
            return Err(DomainError::not_found("Category", id.to_string()));
        }
        if let Some(np) = new_parent {
            if np == id {
                return Err(DomainError::invalid("parent", "category cannot be its own parent"));
            }
            if !self.categories.contains_key(&np) {
                return Err(DomainError::not_found("Category", np.to_string()));
            }
            if self.would_create_cycle(id, np) {
                return Err(DomainError::invalid(
                    "parent",
                    "cannot set a descendant as parent — would create cycle",
                ));
            }
        }

        // Detach from old parent
        let old_parent = self.categories.get(&id).and_then(|c| c.parent);
        if let Some(op) = old_parent {
            if let Some(p) = self.categories.get_mut(&op) {
                p.children.retain(|&c| c != id);
            }
        }

        // Attach to new parent
        if let Some(np) = new_parent {
            if let Some(p) = self.categories.get_mut(&np) {
                if !p.children.contains(&id) {
                    p.children.push(id);
                }
            }
        }

        if let Some(cat) = self.categories.get_mut(&id) {
            cat.parent = new_parent;
            cat.updated_at = now;
        }

        self.recalculate_depths();
        Ok(())
    }
}
