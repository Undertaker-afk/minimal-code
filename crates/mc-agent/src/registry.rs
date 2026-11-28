//! Tool registry with byte-stable definitions (prompt-cache safe, PLAN.md §10.2, L8).

use std::{collections::BTreeMap, fmt, sync::Arc};

use serde_json::{Map, Value};

use crate::tool::Tool;

/// Recursively sorts object keys so serialization never depends on insertion order.
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = Map::new();
            for (k, v) in entries {
                out.insert(k.clone(), canonical(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// Canonical (sorted-key, compact) JSON text of `value`; the identity of a call's arguments.
pub fn canonical_string(value: &Value) -> String {
    canonical(value).to_string()
}

/// How definitions are rendered for the provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefinitionOptions {
    /// `strict: true` on every tool (§10.2).
    pub strict: bool,
    /// `eager_input_streaming: true` so edit bodies stream into the UI preview.
    pub eager_input_streaming: bool,
}

impl Default for DefinitionOptions {
    fn default() -> Self {
        Self {
            strict: true,
            eager_input_streaming: true,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryError {
    Duplicate(String),
    EmptyName,
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(n) => write!(f, "tool `{n}` is registered twice"),
            Self::EmptyName => f.write_str("tool name must not be empty"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// Name-keyed tools; definitions come out sorted by name regardless of registration order.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
    options: DefinitionOptions,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_options(mut self, options: DefinitionOptions) -> Self {
        self.options = options;
        self
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Result<(), RegistryError> {
        let name = tool.name().to_owned();
        if name.is_empty() {
            return Err(RegistryError::EmptyName);
        }
        if self.tools.contains_key(&name) {
            return Err(RegistryError::Duplicate(name));
        }
        self.tools.insert(name, tool);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.get(name)
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tools.keys().map(String::as_str)
    }

    /// Provider tool definitions: sorted by name, schemas with sorted keys. Identical across runs and processes.
    pub fn definitions(&self) -> Vec<mc_llm::Tool> {
        self.tools
            .values()
            .map(|t| mc_llm::Tool {
                name: t.name().to_owned(),
                description: t.description().to_owned(),
                schema: canonical(&t.schema()),
                strict: self.options.strict,
                eager_input_streaming: self.options.eager_input_streaming,
                grammar: t.grammar(),
            })
            .collect()
    }

    /// Stable fingerprint (FNV-1a 64, hex) of the serialized definitions; a change means a cache miss.
    pub fn fingerprint(&self) -> String {
        let text = serde_json::to_string(&self.definitions()).unwrap_or_default();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in text.bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use serde_json::json;

    use super::*;
    use crate::tool::{ToolCtx, ToolResult};

    struct Fake(&'static str, Value);

    #[async_trait]
    impl Tool for Fake {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "d"
        }
        fn schema(&self) -> Value {
            self.1.clone()
        }
        async fn execute(&self, _: Value, _: ToolCtx) -> ToolResult {
            ToolResult::ok("")
        }
    }

    fn registry(order: &[&'static str]) -> ToolRegistry {
        let mut r = ToolRegistry::new();
        for name in order {
            // Same schema, different key insertion order per tool.
            let schema: Value = if name.len() % 2 == 0 {
                serde_json::from_str(r#"{"type":"object","properties":{"b":{"type":"string"},"a":{"type":"string"}}}"#)
            } else {
                serde_json::from_str(r#"{"properties":{"a":{"type":"string"},"b":{"type":"string"}},"type":"object"}"#)
            }
            .unwrap();
            r.register(Arc::new(Fake(name, schema))).unwrap();
        }
        r
    }

    #[test]
    fn definitions_are_sorted_and_byte_stable() {
        let a = registry(&["read", "edit", "search", "run"]);
        let b = registry(&["run", "search", "edit", "read"]);
        let names: Vec<_> = a.definitions().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["edit", "read", "run", "search"]);
        assert_eq!(
            serde_json::to_string(&a.definitions()).unwrap(),
            serde_json::to_string(&b.definitions()).unwrap()
        );
        assert_eq!(a.fingerprint(), b.fingerprint());
    }

    #[test]
    fn schema_keys_are_sorted() {
        let r = registry(&["edit"]);
        let text = serde_json::to_string(&r.definitions()[0].schema).unwrap();
        assert_eq!(
            text,
            r#"{"properties":{"a":{"type":"string"},"b":{"type":"string"}},"type":"object"}"#
        );
    }

    #[test]
    fn duplicate_and_empty_names_are_rejected() {
        let mut r = ToolRegistry::new();
        r.register(Arc::new(Fake("x", json!({})))).unwrap();
        assert_eq!(
            r.register(Arc::new(Fake("x", json!({})))),
            Err(RegistryError::Duplicate("x".into()))
        );
        assert_eq!(r.register(Arc::new(Fake("", json!({})))), Err(RegistryError::EmptyName));
    }

    #[test]
    fn fingerprint_changes_when_a_definition_changes() {
        let a = registry(&["edit"]);
        let mut b = ToolRegistry::new();
        b.register(Arc::new(Fake("edit", json!({"type": "object"})))).unwrap();
        assert_ne!(a.fingerprint(), b.fingerprint());
    }
}
