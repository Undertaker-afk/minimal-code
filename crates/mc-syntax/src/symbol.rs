//! Named constructs and qualified lookup (`:sym:`, including `Type::method`).

use mc_text::LineRange;
use tree_sitter::{Node, Tree};

use crate::lang::Lang;
use crate::lines::LineIndex;

/// One named construct in source order.
///
/// `qualified` uses `::` between scopes (`Applier::apply_ops`, `Greeter::greet`).
/// `depth` is the number of enclosing constructs (`0` at file scope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub kind: &'static str,
    pub name: String,
    pub qualified: String,
    pub range: LineRange,
    pub depth: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    File,
    Impl,
    Trait,
    Type,
    Func,
    Namespace,
}

struct Walk<'a> {
    text: &'a str,
    idx: LineIndex<'a>,
    lang: Lang,
    out: Vec<Symbol>,
    scope: Vec<String>,
    depth: u32,
    container: Container,
    /// Start line of a wrapper (`export`, decorator, template) absorbed by the next symbol.
    start_floor: Option<u32>,
}

pub(crate) fn collect(text: &str, lang: Lang, tree: &Tree) -> Vec<Symbol> {
    let mut walk = Walk {
        text,
        idx: LineIndex::new(text),
        lang,
        out: Vec::new(),
        scope: Vec::new(),
        depth: 0,
        container: Container::File,
        start_floor: None,
    };
    walk.visit(tree.root_node());
    walk.out
}

/// `query` is a bare name or a qualified form. `.` and `::` are the same separator.
pub(crate) fn matches(sym: &Symbol, query: &str) -> bool {
    let raw = query.trim();
    if raw.is_empty() || raw.ends_with(':') || raw.ends_with('.') {
        return false;
    }
    if sym.name == raw || sym.qualified == raw {
        return true;
    }
    let canonical = canonicalize(raw);
    if canonical.is_empty() {
        return false;
    }
    if !canonical.contains("::") {
        return sym.name == canonical;
    }
    sym.qualified == canonical || sym.qualified.ends_with(&format!("::{canonical}"))
}

fn canonicalize(raw: &str) -> String {
    let mut segs = Vec::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if ch == ':' || ch == '.' {
            if !cur.is_empty() {
                segs.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        segs.push(cur);
    }
    segs.join("::")
}

impl<'a> Walk<'a> {
    fn visit(&mut self, node: Node<'_>) {
        if node.is_error() {
            return;
        }
        match self.lang {
            Lang::Rust => self.visit_rust(node),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => self.visit_js(node),
            Lang::Python => self.visit_py(node),
            Lang::Go => self.visit_go(node),
            Lang::C | Lang::Cpp => self.visit_c(node),
            Lang::Bash => self.visit_bash(node),
            Lang::Json => self.visit_json(node),
            Lang::Toml => self.visit_toml(node),
            Lang::Yaml => self.visit_yaml(node),
            Lang::Markdown => self.visit_md(node),
        }
    }

    fn enter(&mut self, extra: &[String], container: Container, body: impl FnOnce(&mut Self)) {
        let len = self.scope.len();
        let depth = self.depth;
        let prev = self.container;
        self.scope.extend(extra.iter().cloned());
        self.depth = self.depth.saturating_add(1);
        self.container = container;
        body(self);
        self.scope.truncate(len);
        self.depth = depth;
        self.container = prev;
    }

    fn record(&mut self, node: Node<'_>, kind: &'static str, name: &str, path: &[String]) {
        let name = name.trim();
        if name.is_empty() || name.contains('\n') {
            return;
        }
        let mut segs = self.scope.clone();
        if path.is_empty() {
            segs.push(name.to_string());
        } else {
            segs.extend(path.iter().cloned());
        }
        let qualified = if segs.is_empty() {
            name.to_string()
        } else {
            segs.join("::")
        };
        let mut start = self.idx.node_start_line(node);
        let end = self.idx.node_end_line(node);
        if let Some(floor) = self.start_floor.take()
            && floor >= 1
            && floor < start
        {
            start = floor;
        }
        if start == 0 || end < start {
            return;
        }
        self.out.push(Symbol {
            kind,
            name: name.to_string(),
            qualified,
            range: LineRange { start, end },
            depth: self.depth,
        });
    }

    fn slice(&self, node: Node<'_>) -> &str {
        let end = node.end_byte().min(self.text.len());
        let start = node.start_byte().min(end);
        &self.text[start..end]
    }

    fn field_nodes<'b>(&self, node: Node<'b>, field: &str) -> Vec<Node<'b>> {
        let mut cursor = node.walk();
        let mut out = Vec::new();
        if !cursor.goto_first_child() {
            return out;
        }
        loop {
            if cursor.field_name() == Some(field) {
                out.push(cursor.node());
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        out
    }

    fn field_string(&self, node: Node<'_>, field: &str) -> Option<String> {
        self.ident_of(node.child_by_field_name(field)?)
    }

    fn ident_of(&self, node: Node<'_>) -> Option<String> {
        if matches!(
            node.kind(),
            "identifier"
                | "type_identifier"
                | "field_identifier"
                | "property_identifier"
                | "namespace_identifier"
                | "private_property_identifier"
                | "word"
                | "variable_name"
                | "bare_key"
                | "package_identifier"
                | "destructor_name"
                | "operator_name"
        ) {
            let text = self.slice(node).trim();
            if text.is_empty() { None } else { Some(text.to_string()) }
        } else if let Some(name) = node.child_by_field_name("name") {
            self.ident_of(name)
        } else {
            None
        }
    }

    fn named<'b>(&self, node: Node<'b>) -> Vec<Node<'b>> {
        let mut cursor = node.walk();
        node.named_children(&mut cursor).collect()
    }

    fn with_floor(&mut self, floor: u32, body: impl FnOnce(&mut Self)) {
        let prev = self.start_floor.take();
        self.start_floor = Some(floor);
        body(self);
        self.start_floor = prev;
    }

    fn visit_rust(&mut self, node: Node<'_>) {
        match node.kind() {
            "source_file" | "declaration_list" | "block" | "enum_variant_list" => {
                for child in self.named(node) {
                    self.visit_rust(child);
                }
            }
            "function_item" | "function_signature_item" => {
                let Some(name) = self.field_string(node, "name") else {
                    return;
                };
                let kind = match self.container {
                    Container::Impl | Container::Trait => "method",
                    _ => "fn",
                };
                self.record(node, kind, &name, &[]);
                if let Some(body) = node.child_by_field_name("body") {
                    self.enter(&[name], Container::Func, |this| this.visit_rust(body));
                }
            }
            "struct_item" => self.rust_container(node, "struct", Container::Type),
            "enum_item" => self.rust_container(node, "enum", Container::Type),
            "union_item" => self.rust_container(node, "union", Container::Type),
            "trait_item" => self.rust_container(node, "trait", Container::Trait),
            "mod_item" => self.rust_container(node, "mod", Container::File),
            "type_item" => self.rust_leaf(node, "type"),
            "const_item" => self.rust_leaf(node, "const"),
            "static_item" => self.rust_leaf(node, "static"),
            "macro_definition" => self.rust_leaf(node, "macro"),
            "enum_variant" => self.rust_leaf(node, "variant"),
            "impl_item" => self.rust_impl(node),
            "foreign_mod_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit_rust(body);
                }
            }
            _ => {}
        }
    }

    fn rust_leaf(&mut self, node: Node<'_>, kind: &'static str) {
        if let Some(name) = self.field_string(node, "name") {
            self.record(node, kind, &name, &[]);
        }
    }

    fn rust_container(&mut self, node: Node<'_>, kind: &'static str, container: Container) {
        let Some(name) = self.field_string(node, "name") else {
            return;
        };
        self.record(node, kind, &name, &[]);
        if let Some(body) = node.child_by_field_name("body") {
            self.enter(&[name], container, |this| this.visit_rust(body));
        }
    }

    fn rust_impl(&mut self, node: Node<'_>) {
        let Some(ty) = node.child_by_field_name("type") else {
            return;
        };
        let segs = type_path(self.text, ty);
        if segs.is_empty() {
            return;
        }
        let name = segs.last().expect("segs non-empty").clone();
        self.record(node, "impl", &name, &segs);
        if let Some(body) = node.child_by_field_name("body") {
            self.enter(&segs, Container::Impl, |this| this.visit_rust(body));
        }
    }

    fn visit_js(&mut self, node: Node<'_>) {
        match node.kind() {
            "program" | "statement_block" | "class_body" | "interface_body" | "enum_body" => {
                for child in self.named(node) {
                    self.visit_js(child);
                }
            }
            "export_statement" | "ambient_declaration" => {
                let floor = self.idx.node_start_line(node);
                self.with_floor(floor, |this| {
                    for child in this.named(node) {
                        if child.kind() != "string" {
                            this.visit_js(child);
                        }
                    }
                });
            }
            "function_declaration"
            | "generator_function_declaration"
            | "method_definition"
            | "method_signature"
            | "abstract_method_signature" => self.js_callable(node),
            "class_declaration" | "abstract_class_declaration" => self.js_body(node, "class"),
            "interface_declaration" => self.js_body(node, "interface"),
            "enum_declaration" => self.js_body(node, "enum"),
            "internal_module" | "module" => self.js_body(node, "namespace"),
            "type_alias_declaration" => self.js_name(node, "type"),
            "public_field_definition" | "field_definition" | "property_signature" | "abstract_property_signature"
                if self.container == Container::Type =>
            {
                self.js_name(node, "field");
            }
            "enum_assignment" => self.js_name(node, "variant"),
            "lexical_declaration" | "variable_declaration" if self.container != Container::Func => {
                self.js_vars(node);
            }
            _ => {}
        }
    }

    fn js_callable(&mut self, node: Node<'_>) {
        let Some(name) = self.field_string(node, "name") else {
            return;
        };
        let kind = if self.container == Container::Type {
            "method"
        } else {
            "fn"
        };
        self.record(node, kind, &name, &[]);
        if let Some(body) = node.child_by_field_name("body") {
            self.enter(&[name], Container::Func, |this| this.visit_js(body));
        }
    }

    fn js_body(&mut self, node: Node<'_>, kind: &'static str) {
        let Some(name) = self.field_string(node, "name") else {
            return;
        };
        self.record(node, kind, &name, &[]);
        if let Some(body) = node.child_by_field_name("body") {
            self.enter(&[name], Container::Type, |this| this.visit_js(body));
        }
    }

    fn js_name(&mut self, node: Node<'_>, kind: &'static str) {
        if let Some(name) = self.field_string(node, "name") {
            self.record(node, kind, &name, &[]);
        }
    }

    fn js_vars(&mut self, node: Node<'_>) {
        let keyword = self.slice(node).trim_start();
        let default_kind = if keyword.starts_with("const") { "const" } else { "var" };
        for child in self.named(node) {
            if child.kind() != "variable_declarator" {
                continue;
            }
            let Some(name_node) = child.child_by_field_name("name") else {
                continue;
            };
            let Some(name) = self.ident_of(name_node) else {
                continue;
            };
            let value = child.child_by_field_name("value");
            let is_fn = value.as_ref().is_some_and(|value| {
                matches!(
                    value.kind(),
                    "arrow_function" | "function" | "function_expression" | "generator_function"
                )
            });
            let kind = if is_fn { "fn" } else { default_kind };
            self.record(child, kind, &name, &[]);
            if let Some(value) = value
                && is_fn
                && let Some(body) = value.child_by_field_name("body")
            {
                self.enter(&[name], Container::Func, |this| this.visit_js(body));
            }
        }
    }

    fn visit_py(&mut self, node: Node<'_>) {
        match node.kind() {
            "module" | "block" => {
                for child in self.named(node) {
                    self.visit_py(child);
                }
            }
            "decorated_definition" => {
                let floor = self.idx.node_start_line(node);
                self.with_floor(floor, |this| {
                    for child in this.named(node) {
                        if matches!(
                            child.kind(),
                            "function_definition" | "class_definition" | "decorated_definition"
                        ) {
                            this.visit_py(child);
                        }
                    }
                });
            }
            "function_definition" => {
                let Some(name) = self.field_string(node, "name") else {
                    return;
                };
                let kind = if self.container == Container::Type {
                    "method"
                } else {
                    "fn"
                };
                self.record(node, kind, &name, &[]);
                if let Some(body) = node.child_by_field_name("body") {
                    self.enter(&[name], Container::Func, |this| this.visit_py(body));
                }
            }
            "class_definition" => {
                let Some(name) = self.field_string(node, "name") else {
                    return;
                };
                self.record(node, "class", &name, &[]);
                if let Some(body) = node.child_by_field_name("body") {
                    self.enter(&[name], Container::Type, |this| this.visit_py(body));
                }
            }
            "expression_statement" if self.container != Container::Func => {
                for child in self.named(node) {
                    if child.kind() == "assignment" {
                        self.py_assign(child);
                    }
                }
            }
            _ => {}
        }
    }

    fn py_assign(&mut self, node: Node<'_>) {
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        if left.kind() != "identifier" {
            return;
        }
        let Some(name) = self.ident_of(left) else {
            return;
        };
        let kind = if self.container == Container::Type {
            "field"
        } else {
            "const"
        };
        self.record(node, kind, &name, &[]);
    }

    fn visit_go(&mut self, node: Node<'_>) {
        match node.kind() {
            "source_file" => {
                for child in self.named(node) {
                    self.visit_go(child);
                }
            }
            "package_clause" => {
                if let Some(name) = self.named(node).into_iter().find_map(|child| self.ident_of(child)) {
                    self.record(node, "package", &name, &[]);
                }
            }
            "function_declaration" => self.go_func(node, "fn", None),
            "method_declaration" => {
                let recv = node
                    .child_by_field_name("receiver")
                    .map(|receiver| type_path(self.text, receiver))
                    .unwrap_or_default();
                self.go_func(node, "method", Some(recv));
            }
            "type_declaration" => {
                for child in self.named(node) {
                    if child.kind() != "type_spec" {
                        continue;
                    }
                    let Some(name) = self.field_string(child, "name") else {
                        continue;
                    };
                    let kind = child
                        .child_by_field_name("type")
                        .map(|ty| match ty.kind() {
                            "struct_type" => "struct",
                            "interface_type" => "interface",
                            _ => "type",
                        })
                        .unwrap_or("type");
                    self.record(child, kind, &name, &[]);
                }
            }
            "const_declaration" if self.container != Container::Func => self.go_specs(node, "const"),
            "var_declaration" if self.container != Container::Func => self.go_specs(node, "var"),
            _ => {}
        }
    }

    fn go_func(&mut self, node: Node<'_>, kind: &'static str, receiver: Option<Vec<String>>) {
        let Some(name) = self.field_string(node, "name") else {
            return;
        };
        if let Some(receiver) = receiver {
            if receiver.is_empty() {
                self.record(node, kind, &name, &[]);
                return;
            }
            let mut path = receiver;
            path.push(name.clone());
            self.record(node, kind, &name, &path);
        } else {
            self.record(node, kind, &name, &[]);
        }
    }

    fn go_specs(&mut self, node: Node<'_>, kind: &'static str) {
        for child in self.named(node) {
            if !matches!(child.kind(), "const_spec" | "var_spec") {
                continue;
            }
            for name_node in self.field_nodes(child, "name") {
                if let Some(name) = self.ident_of(name_node) {
                    self.record(child, kind, &name, &[]);
                }
            }
        }
    }

    fn visit_c(&mut self, node: Node<'_>) {
        match node.kind() {
            "translation_unit"
            | "declaration_list"
            | "field_declaration_list"
            | "linkage_specification"
            | "enumerator_list" => {
                for child in self.named(node) {
                    self.visit_c(child);
                }
            }
            "template_declaration" => {
                let floor = self.idx.node_start_line(node);
                self.with_floor(floor, |this| {
                    for child in this.named(node) {
                        if child.kind() != "template_parameter_list" {
                            this.visit_c(child);
                        }
                    }
                });
            }
            "namespace_definition" => self.c_namespace(node),
            "function_definition" => self.c_function(node),
            "class_specifier" => self.c_type(node, "class"),
            "struct_specifier" => self.c_type(node, "struct"),
            "union_specifier" => self.c_type(node, "union"),
            "enum_specifier" => self.c_type(node, "enum"),
            "enumerator" => self.c_simple(node, "variant"),
            "preproc_def" | "preproc_function_def" => self.c_simple(node, "macro"),
            "alias_declaration" => self.c_simple(node, "type"),
            "type_definition" => self.c_typedef(node),
            "declaration" | "field_declaration" => self.c_declaration(node),
            _ => {}
        }
    }

    fn c_namespace(&mut self, node: Node<'_>) {
        let segs = node
            .child_by_field_name("name")
            .map(|name| self.declarator_path(name))
            .unwrap_or_default();
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        if segs.is_empty() {
            self.visit_c(body);
            return;
        }
        let name = segs.last().expect("segs non-empty").clone();
        self.record(node, "namespace", &name, &segs);
        self.enter(&segs, Container::Namespace, |this| this.visit_c(body));
    }

    fn c_function(&mut self, node: Node<'_>) {
        let Some(declarator) = node.child_by_field_name("declarator") else {
            return;
        };
        let segs = self.declarator_path(declarator);
        if segs.is_empty() {
            return;
        }
        let name = segs.last().expect("segs non-empty").clone();
        let kind = if self.container == Container::Type {
            "method"
        } else {
            "fn"
        };
        self.record(node, kind, &name, &segs);
    }

    fn c_type(&mut self, node: Node<'_>, kind: &'static str) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let segs = self.declarator_path(name_node);
        if segs.is_empty() {
            return;
        }
        let name = segs.last().expect("segs non-empty").clone();
        self.record(node, kind, &name, &segs);
        self.enter(&segs, Container::Type, |this| this.visit_c(body));
    }

    fn c_simple(&mut self, node: Node<'_>, kind: &'static str) {
        if let Some(name) = self.field_string(node, "name") {
            self.record(node, kind, &name, &[]);
        }
    }

    fn c_typedef(&mut self, node: Node<'_>) {
        for declarator in self.field_nodes(node, "declarator") {
            let segs = self.declarator_path(declarator);
            if segs.is_empty() {
                continue;
            }
            let name = segs.last().expect("segs non-empty").clone();
            self.record(node, "type", &name, &segs);
        }
    }

    fn c_declaration(&mut self, node: Node<'_>) {
        if self.container == Container::Func {
            return;
        }
        for child in self.named(node) {
            if matches!(
                child.kind(),
                "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier"
            ) {
                self.visit_c(child);
            }
        }
        for declarator in self.field_nodes(node, "declarator") {
            let segs = self.declarator_path(declarator);
            if segs.is_empty() {
                continue;
            }
            let is_fn = contains_kind(declarator, "function_declarator");
            if !is_fn && self.container == Container::Type {
                continue;
            }
            let name = segs.last().expect("segs non-empty").clone();
            let kind = if is_fn {
                if self.container == Container::Type {
                    "method"
                } else {
                    "fn"
                }
            } else {
                "var"
            };
            self.record(declarator, kind, &name, &segs);
        }
    }

    fn declarator_path(&self, node: Node<'_>) -> Vec<String> {
        match node.kind() {
            "qualified_identifier" => {
                let mut segs = Vec::new();
                for part in self.field_nodes(node, "name") {
                    segs.extend(self.declarator_path(part));
                }
                if segs.is_empty() {
                    for part in self.slice(node).split("::") {
                        let part = part.trim();
                        if !part.is_empty() && !part.starts_with('<') {
                            segs.push(part.to_string());
                        }
                    }
                }
                segs
            }
            "nested_namespace_specifier" => self
                .slice(node)
                .split("::")
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect(),
            "function_declarator"
            | "pointer_declarator"
            | "reference_declarator"
            | "array_declarator"
            | "parenthesized_declarator"
            | "init_declarator"
            | "attributed_declarator"
            | "pointer_type_declarator" => node
                .child_by_field_name("declarator")
                .map(|declarator| self.declarator_path(declarator))
                .unwrap_or_default(),
            _ => {
                if let Some(name) = self.ident_of(node) {
                    return vec![name];
                }
                if let Some(declarator) = node.child_by_field_name("declarator") {
                    return self.declarator_path(declarator);
                }
                if let Some(name) = node.child_by_field_name("name") {
                    return self.declarator_path(name);
                }
                Vec::new()
            }
        }
    }

    fn visit_bash(&mut self, node: Node<'_>) {
        match node.kind() {
            "program" => {
                for child in self.named(node) {
                    self.visit_bash(child);
                }
            }
            "function_definition" => {
                if let Some(name) = self.field_string(node, "name") {
                    self.record(node, "fn", &name, &[]);
                }
            }
            "variable_assignment" if self.container != Container::Func => {
                if let Some(name) = self.field_string(node, "name") {
                    self.record(node, "var", &name, &[]);
                }
            }
            _ => {}
        }
    }

    fn visit_json(&mut self, node: Node<'_>) {
        match node.kind() {
            "document" | "object" | "array" => {
                for child in self.named(node) {
                    self.visit_json(child);
                }
            }
            "pair" => {
                let Some(key) = node.child_by_field_name("key") else {
                    return;
                };
                let name = json_key(self.text, key);
                if name.is_empty() {
                    return;
                }
                self.record(node, "key", &name, &[]);
                if let Some(value) = node.child_by_field_name("value")
                    && matches!(value.kind(), "object" | "array")
                {
                    self.enter(&[name], Container::Namespace, |this| this.visit_json(value));
                }
            }
            _ => {}
        }
    }

    fn visit_toml(&mut self, node: Node<'_>) {
        match node.kind() {
            "document" => {
                for child in self.named(node) {
                    self.visit_toml(child);
                }
            }
            "table" | "table_array_element" => {
                let segs = self
                    .named(node)
                    .into_iter()
                    .find(|child| matches!(child.kind(), "bare_key" | "quoted_key" | "dotted_key"))
                    .map(|key| self.toml_segs(key))
                    .unwrap_or_default();
                if segs.is_empty() {
                    return;
                }
                let name = segs.last().expect("segs non-empty").clone();
                self.record(node, "table", &name, &segs);
                self.enter(&segs, Container::Namespace, |this| {
                    for child in this.named(node) {
                        if child.kind() == "pair" {
                            this.visit_toml(child);
                        }
                    }
                });
            }
            "pair" => {
                let segs = self
                    .named(node)
                    .into_iter()
                    .find(|child| matches!(child.kind(), "bare_key" | "quoted_key" | "dotted_key"))
                    .map(|key| self.toml_segs(key))
                    .unwrap_or_default();
                if segs.is_empty() {
                    return;
                }
                let name = segs.last().expect("segs non-empty").clone();
                self.record(node, "key", &name, &segs);
            }
            _ => {}
        }
    }

    fn toml_segs(&self, node: Node<'_>) -> Vec<String> {
        match node.kind() {
            "bare_key" => {
                let text = self.slice(node).trim();
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![text.to_string()]
                }
            }
            "quoted_key" => {
                let text = unquote(self.slice(node));
                if text.is_empty() { Vec::new() } else { vec![text] }
            }
            "dotted_key" => self
                .named(node)
                .into_iter()
                .flat_map(|child| self.toml_segs(child))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn visit_yaml(&mut self, node: Node<'_>) {
        match node.kind() {
            "stream" | "document" | "block_node" | "flow_node" | "block_mapping" | "flow_mapping" => {
                for child in self.named(node) {
                    self.visit_yaml(child);
                }
            }
            "block_mapping_pair" | "flow_pair" => {
                let Some(key) = node.child_by_field_name("key") else {
                    return;
                };
                let Some(name) = scalar_text(self.text, key) else {
                    return;
                };
                if name.is_empty() {
                    return;
                }
                self.record(node, "key", &name, &[]);
                if let Some(value) = node.child_by_field_name("value") {
                    self.enter(&[name], Container::Namespace, |this| this.visit_yaml(value));
                }
            }
            _ => {}
        }
    }

    fn visit_md(&mut self, node: Node<'_>) {
        if node.kind() == "section" {
            self.md_section(node);
            return;
        }
        for child in self.named(node) {
            self.visit_md(child);
        }
    }

    fn md_section(&mut self, node: Node<'_>) {
        let heading = self
            .named(node)
            .into_iter()
            .find(|child| matches!(child.kind(), "atx_heading" | "setext_heading"));
        let Some(heading) = heading else {
            for child in self.named(node) {
                self.visit_md(child);
            }
            return;
        };
        let Some(title) = heading_title(self.text, heading) else {
            return;
        };
        self.record(node, "heading", &title, &[]);
        self.enter(&[title], Container::File, |this| {
            for child in this.named(node) {
                if child.kind() == "section" {
                    this.md_section(child);
                }
            }
        });
    }
}

fn type_path(text: &str, node: Node<'_>) -> Vec<String> {
    match node.kind() {
        "type_identifier" | "identifier" | "field_identifier" | "package_identifier" => {
            let slice = node_slice(text, node).trim();
            if slice.is_empty() {
                Vec::new()
            } else {
                vec![slice.to_string()]
            }
        }
        "scoped_type_identifier" | "scoped_identifier" => {
            let mut segs = node
                .child_by_field_name("path")
                .map(|path| type_path(text, path))
                .unwrap_or_default();
            if let Some(name) = node.child_by_field_name("name") {
                segs.extend(type_path(text, name));
            }
            segs
        }
        "generic_type" | "generic_type_with_turbofish" => node
            .child_by_field_name("type")
            .map(|ty| type_path(text, ty))
            .unwrap_or_default(),
        "parameter_declaration" | "variadic_parameter_declaration" => node
            .child_by_field_name("type")
            .map(|ty| type_path(text, ty))
            .unwrap_or_default(),
        "qualified_type" => {
            let mut segs = Vec::new();
            if let Some(package) = node.child_by_field_name("package") {
                segs.extend(type_path(text, package));
            }
            if let Some(name) = node.child_by_field_name("name") {
                segs.extend(type_path(text, name));
            }
            segs
        }
        "type_arguments" | "type_parameters" | "lifetime" | "mutable_specifier" => Vec::new(),
        _ => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if matches!(child.kind(), "type_arguments" | "type_parameters" | "lifetime") {
                    continue;
                }
                let segs = type_path(text, child);
                if !segs.is_empty() {
                    return segs;
                }
            }
            Vec::new()
        }
    }
}

fn contains_kind(node: Node<'_>, kind: &str) -> bool {
    if node.kind() == kind {
        return true;
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor).any(|child| contains_kind(child, kind))
}

fn node_slice<'a>(text: &'a str, node: Node<'_>) -> &'a str {
    let end = node.end_byte().min(text.len());
    let start = node.start_byte().min(end);
    &text[start..end]
}

fn json_key(text: &str, node: Node<'_>) -> String {
    let mut cursor = node.walk();
    if let Some(content) = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "string_content")
    {
        return node_slice(text, content).to_string();
    }
    unquote(node_slice(text, node))
}

fn scalar_text(text: &str, node: Node<'_>) -> Option<String> {
    if matches!(
        node.kind(),
        "plain_scalar" | "string_scalar" | "single_quote_scalar" | "double_quote_scalar" | "block_scalar"
    ) {
        let value = unquote(node_slice(text, node));
        if value.is_empty() { None } else { Some(value) }
    } else {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if let Some(value) = scalar_text(text, child) {
                return Some(value);
            }
        }
        None
    }
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(':').trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 {
        let quote = bytes[0];
        if (quote == b'"' || quote == b'\'' || quote == b'`') && bytes[bytes.len() - 1] == quote {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

fn heading_title(text: &str, node: Node<'_>) -> Option<String> {
    if let Some(content) = node.child_by_field_name("heading_content") {
        let title = node_slice(text, content).trim();
        if !title.is_empty() {
            return Some(title.to_string());
        }
    }
    let raw = node_slice(text, node);
    let first = raw.lines().next().unwrap_or("").trim();
    let title = first.trim_start_matches('#').trim().trim_end_matches('#').trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}
