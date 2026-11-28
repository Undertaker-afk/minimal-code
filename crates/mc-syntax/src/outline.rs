//! Structural outlines per PLAN.md §7.1.3.

use std::fmt::Write as _;

use mc_core::LineNo;
use mc_text::LineRange;
use tree_sitter::{Node, Tree};

use crate::block::is_leading_trivia;
use crate::lang::Lang;
use crate::lines::LineIndex;

/// Maximum number of lines kept verbatim for a function/const body without eliding.
const MAX_VERBATIM_BODY_LINES: u32 = 3;

/// Maximum number of lines kept verbatim for a struct/enum/type declaration with field lists.
const MAX_VERBATIM_TYPE_LINES: u32 = 12;

/// Minimum contiguous import lines required before collapsing into `A-B:<kw> … (K lines)`.
const COLLAPSE_IMPORT_THRESHOLD: u32 = 5;

fn is_comment_kind(kind: &str) -> bool {
    matches!(kind, "line_comment" | "block_comment" | "comment")
}

fn is_short(start: LineNo, end: LineNo, max_lines: u32) -> bool {
    end.saturating_sub(start) < max_lines
}
/// Rendered structural outline of a file plus seen/elided line accounting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    /// Rendered outline rows (`N:TEXT`, `A-B:use … (K lines)`, `…`) and trailing `[outline; ...]` footer.
    pub text: String,
    /// Total 1-based lines in the input text.
    pub total_lines: u32,
    /// Number of elided (unseen) lines.
    pub elided_count: u32,
    /// Sorted 1-based line numbers displayed verbatim/anchored (count as seen).
    pub seen_lines: Vec<LineNo>,
    /// Sorted, disjoint, merged 1-based inclusive ranges of unseen/elided lines.
    pub elided_ranges: Vec<LineRange>,
}

enum Event {
    ShowLine { line: LineNo, text: String },
    ImportRun { start: LineNo, end: LineNo },
    QuietElide { start: LineNo, end: LineNo },
}

pub(crate) fn empty_outline(text: &str) -> Outline {
    let idx = LineIndex::new(text);
    let total_lines = idx.line_count();
    let elided_ranges = if total_lines > 0 {
        vec![LineRange {
            start: 1,
            end: total_lines,
        }]
    } else {
        Vec::new()
    };
    Outline {
        text: format!("[outline; {total_lines} lines, {total_lines} elided]\n"),
        total_lines,
        elided_count: total_lines,
        seen_lines: Vec::new(),
        elided_ranges,
    }
}

pub(crate) fn build_outline(text: &str, lang: Lang, tree: &Tree) -> Outline {
    let idx = LineIndex::new(text);
    let total_lines = idx.line_count();
    if total_lines == 0 {
        return Outline {
            text: "[outline; 0 lines, 0 elided]\n".to_string(),
            total_lines: 0,
            elided_count: 0,
            seen_lines: Vec::new(),
            elided_ranges: Vec::new(),
        };
    }

    let mut ctx = OutlineBuilder {
        idx: &idx,
        lang,
        events: Vec::new(),
        seen_mark: vec![false; total_lines as usize],
    };

    let root = tree.root_node();
    match lang {
        Lang::Markdown => ctx.walk_markdown(root),
        Lang::Json => ctx.walk_json(root),
        Lang::Toml => ctx.walk_toml(root),
        Lang::Yaml => ctx.walk_yaml(root),
        _ => ctx.walk_code_children(root),
    }

    ctx.finish()
}

struct OutlineBuilder<'a> {
    idx: &'a LineIndex<'a>,
    lang: Lang,
    events: Vec<Event>,
    seen_mark: Vec<bool>,
}

impl<'a> OutlineBuilder<'a> {
    fn show_verbatim(&mut self, line: LineNo) {
        if let Some(raw) = self.idx.line_text(line) {
            self.show_custom(line, raw.to_string());
        }
    }

    fn show_custom(&mut self, line: LineNo, text: String) {
        if line >= 1 && line <= self.idx.line_count() {
            self.seen_mark[(line - 1) as usize] = true;
            self.events.push(Event::ShowLine { line, text });
        }
    }

    fn show_range_verbatim(&mut self, start: LineNo, end: LineNo) {
        for line in start..=end {
            self.show_verbatim(line);
        }
    }

    fn quiet_elide(&mut self, start: LineNo, end: LineNo) {
        if start <= end && start >= 1 {
            self.events.push(Event::QuietElide { start, end });
        }
    }

    fn has_non_blank_in(&self, start: LineNo, end: LineNo) -> bool {
        (start..=end).any(|l| self.idx.first_non_ws_byte(l).is_some())
    }

    /// Walk code siblings inside `parent`, handling import runs and leading doc-comments/attributes.
    fn walk_code_children(&mut self, parent: Node<'_>) {
        let mut cursor = parent.walk();
        let children: Vec<Node<'_>> = parent.named_children(&mut cursor).collect();
        let mut i = 0;

        while i < children.len() {
            let node = children[i];

            // Group contiguous import declarations.
            if self.is_import(node) {
                let start = self.idx.node_start_line(node);
                let mut end = self.idx.node_end_line(node);
                let mut j = i + 1;
                while j < children.len() && self.is_import(children[j]) {
                    let next_start = self.idx.node_start_line(children[j]);
                    if next_start <= end.saturating_add(1) {
                        end = end.max(self.idx.node_end_line(children[j]));
                        j += 1;
                    } else {
                        break;
                    }
                }
                self.emit_import_run(start, end);
                i = j;
                continue;
            }

            // Collect contiguous leading doc-comments / attributes attached to a kept item.
            if is_leading_trivia(self.lang, node, self.idx.text()) {
                let mut j = i;
                while j + 1 < children.len()
                    && is_leading_trivia(self.lang, children[j + 1], self.idx.text())
                    && self.idx.node_start_line(children[j + 1])
                        <= self.idx.node_end_line(children[j]).saturating_add(1)
                {
                    j += 1;
                }
                if j + 1 < children.len()
                    && self.idx.node_start_line(children[j + 1])
                        <= self.idx.node_end_line(children[j]).saturating_add(1)
                    && self.is_outlined_item(children[j + 1])
                {
                    let is_test = (i..=j).any(|k| self.is_test_attribute(children[k]));
                    self.emit_leading_trivia_run(&children[i..=j]);
                    self.emit_code_item(children[j + 1], is_test);
                    i = j + 2;
                    continue;
                }
            }

            if self.is_outlined_item(node) {
                self.emit_code_item(node, false);
            }
            i += 1;
        }
    }

    fn emit_import_run(&mut self, start: LineNo, end: LineNo) {
        let len = end.saturating_sub(start) + 1;
        if len > COLLAPSE_IMPORT_THRESHOLD {
            self.events.push(Event::ImportRun { start, end });
        } else {
            self.show_range_verbatim(start, end);
        }
    }

    fn emit_leading_trivia_run(&mut self, run: &[Node<'_>]) {
        let mut idx = 0;
        while idx < run.len() {
            let node = run[idx];
            if is_comment_kind(node.kind()) {
                let first_line = self.idx.node_start_line(node);
                let mut last_line = self.idx.node_end_line(node);
                while idx + 1 < run.len() && is_comment_kind(run[idx + 1].kind()) {
                    idx += 1;
                    last_line = last_line.max(self.idx.node_end_line(run[idx]));
                }
                self.show_verbatim(first_line);
                if last_line > first_line {
                    self.quiet_elide(first_line + 1, last_line);
                }
            } else {
                self.emit_leading_trivia(node);
            }
            idx += 1;
        }
    }

    fn emit_leading_trivia(&mut self, node: Node<'_>) {
        let start = self.idx.node_start_line(node);
        let end = self.idx.node_end_line(node);
        if is_comment_kind(node.kind()) {
            self.show_verbatim(start);
            if end > start {
                self.quiet_elide(start + 1, end);
            }
        } else if end.saturating_sub(start) >= MAX_VERBATIM_BODY_LINES {
            let line_text = self.idx.line_text(start).unwrap_or("");
            self.show_custom(start, format!("{} …", line_text.trim_end()));
            self.quiet_elide(start + 1, end);
        } else {
            self.show_range_verbatim(start, end);
        }
    }

    fn is_test_attribute(&self, node: Node<'_>) -> bool {
        if self.lang != Lang::Rust || node.kind() != "attribute_item" {
            return false;
        }
        let s = &self.idx.text()[node.start_byte()..node.end_byte().min(self.idx.text().len())];
        s.contains("test")
    }

    fn is_import(&self, node: Node<'_>) -> bool {
        match self.lang {
            Lang::Rust => matches!(node.kind(), "use_declaration" | "extern_crate_declaration"),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => node.kind() == "import_statement",
            Lang::Python => matches!(
                node.kind(),
                "import_statement" | "import_from_statement" | "future_import_statement"
            ),
            Lang::Go => node.kind() == "import_declaration",
            Lang::C | Lang::Cpp => node.kind() == "preproc_include",
            Lang::Bash => {
                node.kind() == "command"
                    && node
                        .child_by_field_name("name")
                        .map(|n| &self.idx.text()[n.start_byte()..n.end_byte()])
                        .is_some_and(|name| name == "source" || name == ".")
            }
            _ => false,
        }
    }

    fn is_outlined_item(&self, node: Node<'_>) -> bool {
        let kind = node.kind();
        match self.lang {
            Lang::Rust => matches!(
                kind,
                "function_item"
                    | "function_signature_item"
                    | "struct_item"
                    | "enum_item"
                    | "trait_item"
                    | "impl_item"
                    | "type_item"
                    | "const_item"
                    | "static_item"
                    | "mod_item"
                    | "macro_definition"
                    | "foreign_mod_item"
            ),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => match kind {
                "export_statement" => {
                    let mut c = node.walk();
                    let inner = node.named_children(&mut c).find(|n| n.kind() != "decorator");
                    inner.is_none_or(|n| self.is_outlined_item(n))
                }
                _ => matches!(
                    kind,
                    "function_declaration"
                        | "generator_function_declaration"
                        | "function_signature"
                        | "method_definition"
                        | "class_declaration"
                        | "abstract_class_declaration"
                        | "interface_declaration"
                        | "type_alias_declaration"
                        | "enum_declaration"
                        | "internal_module"
                        | "module"
                        | "ambient_declaration"
                        | "lexical_declaration"
                        | "variable_declaration"
                        | "public_field_definition"
                        | "field_definition"
                        | "property_signature"
                ),
            },
            Lang::Python => {
                matches!(
                    kind,
                    "decorated_definition"
                        | "function_definition"
                        | "class_definition"
                        | "type_alias_statement"
                        | "expression_statement"
                ) && (kind != "expression_statement" || self.is_python_assignment(node))
            }
            Lang::Go => matches!(
                kind,
                "package_clause"
                    | "function_declaration"
                    | "method_declaration"
                    | "type_declaration"
                    | "const_declaration"
                    | "var_declaration"
            ),
            Lang::C | Lang::Cpp => matches!(
                kind,
                "function_definition"
                    | "struct_specifier"
                    | "union_specifier"
                    | "enum_specifier"
                    | "type_definition"
                    | "class_specifier"
                    | "namespace_definition"
                    | "template_declaration"
                    | "preproc_def"
                    | "preproc_function_def"
                    | "declaration"
                    | "alias_declaration"
                    | "using_declaration"
            ),
            Lang::Bash => matches!(
                kind,
                "function_definition" | "variable_assignment" | "declaration_command"
            ),
            _ => false,
        }
    }

    fn is_python_assignment(&self, node: Node<'_>) -> bool {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .any(|c| matches!(c.kind(), "assignment" | "augmented_assignment"))
    }

    fn emit_code_item(&mut self, node: Node<'_>, is_test: bool) {
        match self.lang {
            Lang::Rust => self.emit_rust_item(node, is_test),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => self.emit_ts_js_item(node),
            Lang::Python => self.emit_python_item(node),
            Lang::Go => self.emit_go_item(node),
            Lang::C | Lang::Cpp => self.emit_c_cpp_item(node),
            Lang::Bash => self.emit_bash_item(node),
            _ => {}
        }
    }

    fn emit_rust_item(&mut self, node: Node<'_>, is_test: bool) {
        match node.kind() {
            "function_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.emit_brace_function(node, body, is_test);
                } else {
                    self.show_range_verbatim(self.idx.node_start_line(node), self.idx.node_end_line(node));
                }
            }
            "impl_item" | "trait_item" | "mod_item" | "foreign_mod_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.emit_brace_container(node, body);
                } else {
                    self.show_range_verbatim(self.idx.node_start_line(node), self.idx.node_end_line(node));
                }
            }
            "struct_item" | "enum_item" | "type_item" => {
                self.emit_type_decl(node);
            }
            "const_item" | "static_item" | "macro_definition" | "function_signature_item" => {
                self.emit_const_or_short(node);
            }
            _ => {}
        }
    }

    fn emit_ts_js_item(&mut self, node: Node<'_>) {
        match node.kind() {
            "export_statement" => {
                let mut cursor = node.walk();
                let children: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
                for &child in &children {
                    if child.kind() == "decorator" {
                        self.emit_leading_trivia(child);
                    }
                }
                if let Some(&inner) = children.iter().find(|n| n.kind() != "decorator") {
                    let outer_start = self.idx.node_start_line(node);
                    let inner_start = self.idx.node_start_line(inner);
                    // Preserve `export` prefix line if `export` starts on the same line as `inner`
                    // by passing `outer_start` as the effective header start.
                    self.emit_ts_js_inner(outer_start, inner_start, node, inner);
                } else {
                    self.emit_const_or_short(node);
                }
            }
            _ => {
                let start = self.idx.node_start_line(node);
                self.emit_ts_js_inner(start, start, node, node);
            }
        }
    }

    fn emit_ts_js_inner(&mut self, header_start: LineNo, _inner_start: LineNo, outer: Node<'_>, inner: Node<'_>) {
        match inner.kind() {
            "function_declaration" | "generator_function_declaration" | "method_definition" => {
                if let Some(body) = inner.child_by_field_name("body") {
                    self.emit_brace_function_from(header_start, outer, body, false);
                } else {
                    self.show_range_verbatim(header_start, self.idx.node_end_line(outer));
                }
            }
            "class_declaration"
            | "abstract_class_declaration"
            | "interface_declaration"
            | "internal_module"
            | "module" => {
                if inner.kind() == "interface_declaration"
                    && is_short(header_start, self.idx.node_end_line(outer), MAX_VERBATIM_TYPE_LINES)
                {
                    self.show_range_verbatim(header_start, self.idx.node_end_line(outer));
                } else if let Some(body) = inner.child_by_field_name("body") {
                    self.emit_brace_container_from(header_start, outer, body);
                } else {
                    self.show_range_verbatim(header_start, self.idx.node_end_line(outer));
                }
            }
            "enum_declaration" | "type_alias_declaration" => {
                self.emit_type_decl_from(header_start, outer);
            }
            "lexical_declaration" | "variable_declaration" => {
                // Check if this is `const foo = (...) => { ... }`.
                if let Some(body) = self.find_ts_arrow_body(inner) {
                    if body.kind() == "statement_block" {
                        self.emit_brace_function_from(header_start, outer, body, false);
                    } else {
                        self.emit_const_or_short_from(header_start, outer);
                    }
                } else {
                    self.emit_const_or_short_from(header_start, outer);
                }
            }
            "ambient_declaration" => {
                if let Some(body) = inner.child_by_field_name("body") {
                    self.emit_brace_container_from(header_start, outer, body);
                } else {
                    self.emit_const_or_short_from(header_start, outer);
                }
            }
            _ => {
                self.emit_const_or_short_from(header_start, outer);
            }
        }
    }

    fn find_ts_arrow_body<'t>(&self, decl: Node<'t>) -> Option<Node<'t>> {
        let mut c1 = decl.walk();
        for child in decl.named_children(&mut c1) {
            if child.kind() == "variable_declarator"
                && let Some(val) = child.child_by_field_name("value")
                && matches!(val.kind(), "arrow_function" | "function_expression" | "function")
            {
                return val.child_by_field_name("body");
            }
        }
        None
    }

    fn emit_python_item(&mut self, node: Node<'_>) {
        match node.kind() {
            "decorated_definition" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "decorator" {
                        self.emit_leading_trivia(child);
                    } else {
                        self.emit_python_item(child);
                    }
                }
            }
            "function_definition" => {
                let start = self.idx.node_start_line(node);
                let end = self.idx.node_end_line(node);
                if let Some(body) = node.child_by_field_name("body") {
                    let body_start = self.idx.node_start_line(body);
                    let body_end = self.idx.node_end_line(body);
                    if !is_short(body_start, body_end, MAX_VERBATIM_BODY_LINES) {
                        let sig_end = body_start.saturating_sub(1).max(start);
                        for line in start..sig_end {
                            self.show_verbatim(line);
                        }
                        let raw = self.idx.line_text(sig_end).unwrap_or("");
                        self.show_custom(sig_end, format!("{} {{ … }}", raw.trim_end()));
                        self.quiet_elide(sig_end + 1, end);
                    } else {
                        self.show_range_verbatim(start, end);
                    }
                } else {
                    self.show_range_verbatim(start, end);
                }
            }
            "class_definition" => {
                let start = self.idx.node_start_line(node);
                let end = self.idx.node_end_line(node);
                if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
                    self.show_range_verbatim(start, end);
                    return;
                }
                if let Some(body) = node.child_by_field_name("body") {
                    let body_start = self.idx.node_start_line(body);
                    let sig_end = body_start.saturating_sub(1).max(start);
                    let has_members = self.has_python_class_members(body);
                    if has_members {
                        self.show_range_verbatim(start, sig_end);
                        self.walk_code_children(body);
                    } else {
                        for line in start..sig_end {
                            self.show_verbatim(line);
                        }
                        let raw = self.idx.line_text(sig_end).unwrap_or("");
                        self.show_custom(sig_end, format!("{} {{ … }}", raw.trim_end()));
                        self.quiet_elide(sig_end + 1, end);
                    }
                } else {
                    self.show_range_verbatim(start, end);
                }
            }
            _ => {
                self.emit_const_or_short(node);
            }
        }
    }

    fn has_python_class_members(&self, body: Node<'_>) -> bool {
        let mut cursor = body.walk();
        body.named_children(&mut cursor).any(|c| {
            matches!(
                c.kind(),
                "function_definition" | "decorated_definition" | "class_definition"
            )
        })
    }

    fn emit_go_item(&mut self, node: Node<'_>) {
        match node.kind() {
            "function_declaration" | "method_declaration" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.emit_brace_function(node, body, false);
                } else {
                    self.show_range_verbatim(self.idx.node_start_line(node), self.idx.node_end_line(node));
                }
            }
            "type_declaration" => {
                self.emit_type_decl(node);
            }
            _ => {
                self.emit_const_or_short(node);
            }
        }
    }

    fn emit_c_cpp_item(&mut self, node: Node<'_>) {
        match node.kind() {
            "template_declaration" => {
                let mut cursor = node.walk();
                let inner = node
                    .named_children(&mut cursor)
                    .find(|c| c.kind() != "template_parameter_list");
                if let Some(inner) = inner {
                    let start = self.idx.node_start_line(node);
                    match inner.kind() {
                        "function_definition" => {
                            if let Some(body) = inner.child_by_field_name("body") {
                                self.emit_brace_function_from(start, node, body, false);
                            } else {
                                self.show_range_verbatim(start, self.idx.node_end_line(node));
                            }
                        }
                        "class_specifier" | "struct_specifier" => {
                            if let Some(body) = inner.child_by_field_name("body") {
                                self.emit_brace_container_from(start, node, body);
                            } else {
                                self.emit_type_decl_from(start, node);
                            }
                        }
                        _ => self.emit_const_or_short(node),
                    }
                } else {
                    self.emit_const_or_short(node);
                }
            }
            "function_definition" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.emit_brace_function(node, body, false);
                } else {
                    self.show_range_verbatim(self.idx.node_start_line(node), self.idx.node_end_line(node));
                }
            }
            "namespace_definition" | "class_specifier" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.emit_brace_container(node, body);
                } else {
                    self.emit_type_decl(node);
                }
            }
            "struct_specifier" | "union_specifier" | "enum_specifier" | "type_definition" => {
                self.emit_type_decl(node);
            }
            _ => {
                self.emit_const_or_short(node);
            }
        }
    }

    fn emit_bash_item(&mut self, node: Node<'_>) {
        if node.kind() == "function_definition" {
            if let Some(body) = node.child_by_field_name("body") {
                self.emit_brace_function(node, body, false);
            } else {
                self.show_range_verbatim(self.idx.node_start_line(node), self.idx.node_end_line(node));
            }
        } else {
            self.emit_const_or_short(node);
        }
    }

    fn emit_brace_function(&mut self, node: Node<'_>, body: Node<'_>, is_test: bool) {
        self.emit_brace_function_from(self.idx.node_start_line(node), node, body, is_test);
    }

    fn emit_brace_function_from(&mut self, start: LineNo, node: Node<'_>, body: Node<'_>, is_test: bool) {
        let end = self.idx.node_end_line(node);
        let body_start = self.idx.node_start_line(body);
        let body_end = self.idx.node_end_line(body);
        let inner_lines = body_end.saturating_sub(body_start).saturating_sub(1);
        let should_elide = if is_test {
            end > start
        } else {
            inner_lines > MAX_VERBATIM_BODY_LINES
        };
        if !should_elide {
            self.show_range_verbatim(start, end);
            return;
        }
        self.emit_elided_with_brace(start, end, body);
    }

    fn emit_brace_container(&mut self, node: Node<'_>, body: Node<'_>) {
        self.emit_brace_container_from(self.idx.node_start_line(node), node, body);
    }

    fn emit_brace_container_from(&mut self, start: LineNo, node: Node<'_>, body: Node<'_>) {
        let end = self.idx.node_end_line(node);
        if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
            self.show_range_verbatim(start, end);
            return;
        }

        // Check if container has any outlineable members inside `body`.
        let mut cursor = body.walk();
        let has_outlined_children = body
            .named_children(&mut cursor)
            .any(|c| self.is_outlined_item(c) || is_leading_trivia(self.lang, c, self.idx.text()));
        if !has_outlined_children {
            self.emit_elided_with_brace(start, end, body);
            return;
        }

        let body_start = self.idx.node_start_line(body);
        self.show_range_verbatim(start, body_start);
        self.walk_code_children(body);
        // Keep closing `}` if it sits on its own line after the body members.
        if end > body_start && self.idx.line_text(end).is_some_and(|l| l.trim() == "}") {
            self.show_verbatim(end);
        }
    }

    fn emit_elided_with_brace(&mut self, start: LineNo, end: LineNo, body: Node<'_>) {
        let body_start = self.idx.node_start_line(body);
        if body_start > start && self.idx.line_text(body_start).is_some_and(|l| l.trim() == "{") {
            let sig_end = body_start - 1;
            for line in start..sig_end {
                self.show_verbatim(line);
            }
            let raw = self.idx.line_text(sig_end).unwrap_or("");
            self.show_custom(sig_end, format!("{} {{ … }}", raw.trim_end()));
            self.quiet_elide(sig_end + 1, end);
        } else {
            for line in start..body_start {
                self.show_verbatim(line);
            }
            let (line_s, _) = self.idx.line_span(body_start).unwrap_or((0, 0));
            let prefix_len = body.start_byte().saturating_sub(line_s);
            let raw = self.idx.line_text(body_start).unwrap_or("");
            let prefix = raw.get(..prefix_len).unwrap_or(raw).trim_end();
            if prefix.is_empty() {
                self.show_custom(body_start, "{ … }".to_string());
            } else {
                self.show_custom(body_start, format!("{prefix} {{ … }}"));
            }
            self.quiet_elide(body_start + 1, end);
        }
    }

    fn emit_type_decl(&mut self, node: Node<'_>) {
        self.emit_type_decl_from(self.idx.node_start_line(node), node);
    }

    fn emit_type_decl_from(&mut self, start: LineNo, node: Node<'_>) {
        let end = self.idx.node_end_line(node);
        if is_short(start, end, MAX_VERBATIM_TYPE_LINES) {
            self.show_range_verbatim(start, end);
        } else {
            self.emit_collapsed_opener(start, end);
        }
    }

    fn emit_const_or_short(&mut self, node: Node<'_>) {
        self.emit_const_or_short_from(self.idx.node_start_line(node), node);
    }

    fn emit_const_or_short_from(&mut self, start: LineNo, node: Node<'_>) {
        let end = self.idx.node_end_line(node);
        if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
            self.show_range_verbatim(start, end);
        } else {
            self.emit_collapsed_opener(start, end);
        }
    }

    fn emit_collapsed_opener(&mut self, start: LineNo, end: LineNo) {
        let raw = self.idx.line_text(start).unwrap_or("");
        let trimmed = raw.trim_end();
        let summary = if trimmed.ends_with('{') {
            format!("{trimmed} … }}")
        } else if trimmed.ends_with('[') {
            format!("{trimmed} … ]")
        } else if trimmed.ends_with('(') {
            format!("{trimmed} … )")
        } else {
            format!("{trimmed} {{ … }}")
        };
        self.show_custom(start, summary);
        self.quiet_elide(start + 1, end);
    }

    fn walk_markdown(&mut self, node: Node<'_>) {
        let kind = node.kind();
        if kind == "atx_heading" {
            self.show_verbatim(self.idx.node_start_line(node));
            return;
        }
        if kind == "setext_heading" {
            let start = self.idx.node_start_line(node);
            let end = self.idx.node_end_line(node);
            self.show_range_verbatim(start, end);
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk_markdown(child);
        }
    }

    fn walk_json(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        let Some(top) = root.named_children(&mut cursor).next() else {
            return;
        };
        let start = self.idx.node_start_line(top);
        let end = self.idx.node_end_line(top);
        if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
            self.show_range_verbatim(start, end);
            return;
        }
        if top.kind() == "object" {
            self.show_verbatim(start);
            let mut c = top.walk();
            for child in top.named_children(&mut c) {
                if child.kind() == "pair" {
                    let ps = self.idx.node_start_line(child);
                    let pe = self.idx.node_end_line(child);
                    if is_short(ps, pe, MAX_VERBATIM_BODY_LINES) {
                        self.show_range_verbatim(ps, pe);
                    } else {
                        self.emit_collapsed_opener(ps, pe);
                    }
                }
            }
            if end > start && self.idx.line_text(end).is_some_and(|l| l.trim() == "}") {
                self.show_verbatim(end);
            }
        } else {
            self.emit_collapsed_opener(start, end);
        }
    }

    fn walk_toml(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            let start = self.idx.node_start_line(child);
            let end = self.idx.node_end_line(child);
            match child.kind() {
                "table" | "table_array_element" => {
                    if is_short(start, end, MAX_VERBATIM_BODY_LINES + 1) {
                        self.show_range_verbatim(start, end);
                    } else {
                        self.show_verbatim(start);
                    }
                }
                "pair" => {
                    if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
                        self.show_range_verbatim(start, end);
                    } else {
                        self.emit_collapsed_opener(start, end);
                    }
                }
                _ => {}
            }
        }
    }

    fn walk_yaml(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            if child.kind() == "document" {
                self.walk_yaml_doc(child);
            }
        }
    }

    fn walk_yaml_doc(&mut self, doc: Node<'_>) {
        let Some(mapping) = self.find_yaml_mapping(doc) else {
            return;
        };
        let mut cursor = mapping.walk();
        for pair in mapping.named_children(&mut cursor) {
            if pair.kind() != "block_mapping_pair" {
                continue;
            }
            let start = self.idx.node_start_line(pair);
            let end = self.idx.node_end_line(pair);
            if is_short(start, end, MAX_VERBATIM_BODY_LINES) {
                self.show_range_verbatim(start, end);
                continue;
            }
            self.show_verbatim(start);
            if let Some(value) = pair.child_by_field_name("value")
                && let Some(sub_map) = self.find_yaml_mapping(value)
            {
                let mut sub_c = sub_map.walk();
                for sub_pair in sub_map.named_children(&mut sub_c) {
                    if sub_pair.kind() == "block_mapping_pair" {
                        let ss = self.idx.node_start_line(sub_pair);
                        let se = self.idx.node_end_line(sub_pair);
                        if is_short(ss, se, MAX_VERBATIM_BODY_LINES) {
                            self.show_range_verbatim(ss, se);
                        } else {
                            self.show_verbatim(ss);
                        }
                    }
                }
            }
        }
    }

    fn find_yaml_mapping<'t>(&self, node: Node<'t>) -> Option<Node<'t>> {
        if node.kind() == "block_mapping" {
            return Some(node);
        }
        let mut c = node.walk();
        for child in node.named_children(&mut c) {
            if let Some(m) = self.find_yaml_mapping(child) {
                return Some(m);
            }
        }
        None
    }

    fn finish(self) -> Outline {
        let total_lines = self.idx.line_count();
        let mut seen_lines = Vec::new();
        for (i, &seen) in self.seen_mark.iter().enumerate() {
            if seen {
                seen_lines.push((i as u32) + 1);
            }
        }

        let elided_ranges = compute_elided_ranges(&self.seen_mark, total_lines);
        let elided_count = total_lines - (seen_lines.len() as u32);

        // Collect quiet-elided intervals so we don't emit redundant `…` after `{ … }`.
        let mut quiet_spans: Vec<(LineNo, LineNo)> = Vec::new();
        for ev in &self.events {
            if let Event::QuietElide { start, end } = *ev {
                quiet_spans.push((start, end));
            }
        }
        let is_quiet_covered = |start: LineNo, end: LineNo| -> bool {
            if !self.has_non_blank_in(start, end) {
                return true;
            }
            (start..=end).all(|l| {
                self.idx.first_non_ws_byte(l).is_none() || quiet_spans.iter().any(|&(qs, qe)| l >= qs && l <= qe)
            })
        };

        let mut text = String::new();
        let mut cursor: LineNo = 1;
        let mut last_was_gap = false;

        for ev in &self.events {
            match ev {
                Event::ShowLine { line, text: line_text } => {
                    if *line > cursor && !is_quiet_covered(cursor, *line - 1) && !last_was_gap {
                        text.push_str("…\n");
                    }
                    let _ = writeln!(text, "{line}:{line_text}");
                    cursor = cursor.max(*line + 1);
                    last_was_gap = false;
                }
                Event::ImportRun { start, end } => {
                    if *start > cursor && !is_quiet_covered(cursor, *start - 1) && !last_was_gap {
                        text.push_str("…\n");
                    }
                    let count = end - start + 1;
                    let kw = self.lang.import_keyword();
                    let _ = writeln!(text, "{start}-{end}:{kw} … ({count} lines)");
                    cursor = cursor.max(*end + 1);
                    last_was_gap = false;
                }
                Event::QuietElide { .. } => {}
            }
        }

        if cursor <= total_lines && !is_quiet_covered(cursor, total_lines) {
            text.push_str("…\n");
        }

        if elided_count == 0 {
            let _ = writeln!(text, "[outline; {total_lines} lines, 0 elided]");
        } else {
            let selector = format_footer_ranges(&elided_ranges);
            let _ = writeln!(
                text,
                "[outline; {total_lines} lines, {elided_count} elided — read ranges e.g. :{selector}]"
            );
        }

        Outline {
            text,
            total_lines,
            elided_count,
            seen_lines,
            elided_ranges,
        }
    }
}

fn compute_elided_ranges(seen_mark: &[bool], total_lines: u32) -> Vec<LineRange> {
    let mut ranges = Vec::new();
    let mut run_start: Option<u32> = None;
    for (idx, &seen) in seen_mark.iter().enumerate() {
        let line = (idx as u32) + 1;
        if !seen {
            if run_start.is_none() {
                run_start = Some(line);
            }
        } else if let Some(start) = run_start.take() {
            ranges.push(LineRange { start, end: line - 1 });
        }
    }
    if let Some(start) = run_start {
        ranges.push(LineRange {
            start,
            end: total_lines,
        });
    }
    ranges
}

fn format_footer_ranges(ranges: &[LineRange]) -> String {
    let multi: Vec<LineRange> = ranges.iter().copied().filter(|r| r.end > r.start).take(3).collect();
    let chosen: Vec<LineRange> = if multi.is_empty() {
        ranges.iter().copied().take(3).collect()
    } else {
        multi
    };
    chosen
        .iter()
        .map(|r| {
            if r.start == r.end {
                r.start.to_string()
            } else {
                format!("{}-{}", r.start, r.end)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}
