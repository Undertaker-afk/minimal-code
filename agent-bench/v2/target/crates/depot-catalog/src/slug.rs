//! ## `slug` module
//!
//! Deterministic slug generation and uniqueness helpers.

use std::collections::HashSet;

/// Generates URL-friendly slugs from product names.
pub struct SlugGenerator {
    used: HashSet<String>,
}

impl SlugGenerator {
    pub fn new() -> Self {
        SlugGenerator {
            used: HashSet::new(),
        }
    }

    /// Generate a slug from a name. Lowercases, replaces non-alphanumeric runs with '-',
    /// trims leading/trailing dashes, and ensures uniqueness by appending -2, -3, etc.
    pub fn generate(&mut self, name: &str) -> String {
        let base = Self::slugify(name);
        if base.is_empty() {
            return self.unique("item".to_string());
        }
        self.unique(base)
    }

    /// Generate a slug without tracking uniqueness (deterministic for same input).
    pub fn slugify(name: &str) -> String {
        let mut slug = String::new();
        let mut prev_dash = false;
        for ch in name.chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                prev_dash = false;
            } else if !prev_dash && !slug.is_empty() {
                slug.push('-');
                prev_dash = true;
            }
        }
        // Trim trailing dash
        while slug.ends_with('-') {
            slug.pop();
        }
        slug
    }

    fn unique(&mut self, base: String) -> String {
        if !self.used.contains(&base) {
            self.used.insert(base.clone());
            return base;
        }
        let mut n = 2u32;
        loop {
            let candidate = format!("{}-{}", base, n);
            if !self.used.contains(&candidate) {
                self.used.insert(candidate.clone());
                return candidate;
            }
            n += 1;
        }
    }

    pub fn is_used(&self, slug: &str) -> bool {
        self.used.contains(slug)
    }

    pub fn reserve(&mut self, slug: String) -> bool {
        if self.used.contains(&slug) {
            return false;
        }
        self.used.insert(slug);
        true
    }
}

impl Default for SlugGenerator {
    fn default() -> Self {
        Self::new()
    }
}
