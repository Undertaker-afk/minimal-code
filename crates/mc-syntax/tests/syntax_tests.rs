use std::collections::BTreeSet;
use std::path::Path;

use mc_syntax::{Lang, Outline, SyntaxCache, block_end, enclosing_chain, has_parse_errors, outline};

fn assert_outline_partition(out: &Outline) {
    // `seen_lines` must be strictly increasing within 1..=total_lines.
    for w in out.seen_lines.windows(2) {
        assert!(w[0] < w[1], "seen_lines not strictly increasing: {:?}", out.seen_lines);
    }
    for &l in &out.seen_lines {
        assert!(
            l >= 1 && l <= out.total_lines,
            "seen line {l} out of 1..={}",
            out.total_lines
        );
    }

    // `elided_ranges` must be disjoint, non-adjacent, sorted, within 1..=total_lines.
    for r in &out.elided_ranges {
        assert!(r.start >= 1 && r.start <= r.end && r.end <= out.total_lines);
    }
    for w in out.elided_ranges.windows(2) {
        assert!(
            w[0].end + 1 < w[1].start,
            "elided_ranges not merged: {:?}",
            out.elided_ranges
        );
    }

    let seen_set: BTreeSet<u32> = out.seen_lines.iter().copied().collect();
    let mut elided_set: BTreeSet<u32> = BTreeSet::new();
    for r in &out.elided_ranges {
        for l in r.start..=r.end {
            assert!(!seen_set.contains(&l), "line {l} in both seen and elided");
            assert!(elided_set.insert(l), "duplicate elided line {l}");
        }
    }
    assert_eq!(elided_set.len() as u32, out.elided_count);
    assert_eq!(seen_set.len() as u32 + out.elided_count, out.total_lines);
}

#[test]
fn registry_maps_extensions_and_paths() {
    assert_eq!(Lang::all().len(), 13);
    assert_eq!(Lang::from_extension("rs"), Some(Lang::Rust));
    assert_eq!(Lang::from_extension(".RS"), Some(Lang::Rust));
    assert_eq!(Lang::from_extension("ts"), Some(Lang::TypeScript));
    assert_eq!(Lang::from_extension("mts"), Some(Lang::TypeScript));
    assert_eq!(Lang::from_extension("tsx"), Some(Lang::Tsx));
    assert_eq!(Lang::from_extension("js"), Some(Lang::JavaScript));
    assert_eq!(Lang::from_extension("jsx"), Some(Lang::JavaScript));
    assert_eq!(Lang::from_extension("py"), Some(Lang::Python));
    assert_eq!(Lang::from_extension("go"), Some(Lang::Go));
    assert_eq!(Lang::from_extension("json"), Some(Lang::Json));
    assert_eq!(Lang::from_extension("toml"), Some(Lang::Toml));
    assert_eq!(Lang::from_extension("md"), Some(Lang::Markdown));
    assert_eq!(Lang::from_extension("markdown"), Some(Lang::Markdown));
    assert_eq!(Lang::from_extension("sh"), Some(Lang::Bash));
    assert_eq!(Lang::from_extension("bash"), Some(Lang::Bash));
    assert_eq!(Lang::from_extension("c"), Some(Lang::C));
    assert_eq!(Lang::from_extension("cpp"), Some(Lang::Cpp));
    assert_eq!(Lang::from_extension("yaml"), Some(Lang::Yaml));
    assert_eq!(Lang::from_extension("yml"), Some(Lang::Yaml));

    assert_eq!(Lang::from_extension(""), None);
    assert_eq!(Lang::from_extension("txt"), None);
    assert_eq!(Lang::from_path(Path::new("src/main.rs")), Some(Lang::Rust));
    assert_eq!(Lang::from_path(Path::new("README.md")), Some(Lang::Markdown));
    assert_eq!(Lang::from_path(Path::new("Makefile")), None);

    for &lang in Lang::all() {
        assert!(!lang.name().is_empty());
        assert!(!lang.extensions().is_empty());
        for &ext in lang.extensions() {
            assert_eq!(Lang::from_extension(ext), Some(lang));
        }
    }
}

#[test]
fn cache_hits_misses_and_eviction() {
    let mut cache = SyntaxCache::with_capacity(2);
    let a = "fn a() {\n    let x = 1;\n}\n";
    let b = "fn b() {\n    let y = 2;\n}\n";
    let c = "fn c() {\n    let z = 3;\n}\n";

    assert_eq!(cache.block_end(a, Lang::Rust, 1), Some(3));
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // Same text reused across operations hits cache.
    assert!(!cache.has_parse_errors(a, Lang::Rust));
    assert_eq!(cache.enclosing_chain(a, Lang::Rust, 2).len(), 3);
    let _ = cache.outline(a, Lang::Rust);
    assert_eq!(cache.hits(), 3);
    assert_eq!(cache.misses(), 1);

    // Different language on same text is a miss, not a collision.
    assert!(cache.has_parse_errors(a, Lang::Json));
    assert_eq!(cache.misses(), 2);
    assert_eq!(cache.len(), 2);

    // Inserting `b` evicts oldest (`(Rust, a)`), keeping `(Json, a)` and `(Rust, b)`.
    assert_eq!(cache.block_end(b, Lang::Rust, 1), Some(3));
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.misses(), 3);

    // Touching `(Json, a)` promotes it; inserting `(Rust, c)` evicts `(Rust, b)`.
    assert!(cache.has_parse_errors(a, Lang::Json));
    assert_eq!(cache.hits(), 4);
    assert_eq!(cache.block_end(c, Lang::Rust, 1), Some(3));
    assert_eq!(cache.misses(), 4);

    // `(Rust, b)` was evicted -> miss.
    assert_eq!(cache.block_end(b, Lang::Rust, 1), Some(3));
    assert_eq!(cache.misses(), 5);

    cache.clear();
    assert!(cache.is_empty());
    assert_eq!(cache.hits(), 0);
    assert_eq!(cache.misses(), 0);
}

#[test]
fn rust_outline_block_end_chain_and_errors() {
    let src = "\
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;

pub const LIMIT: usize = 64;

/// Summary doc line 1.
/// Extra doc detail elided.
#[inline]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub fn tiny(&self) -> i32 {
        self.x
    }

    pub fn long_fn(&self) -> i32 {
        let a = self.x;
        let b = self.y;
        let c = a + b;
        c * 2
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn checks_point() {
        let p = 1;
        assert_eq!(p, 1);
    }
}
";
    let out = outline(src, Lang::Rust);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1-6:use … (6 lines)
8:pub const LIMIT: usize = 64;
10:/// Summary doc line 1.
12:#[inline]
13:pub struct Point {
14:    pub x: i32,
15:    pub y: i32,
16:}
18:impl Point {
19:    pub fn tiny(&self) -> i32 {
20:        self.x
21:    }
23:    pub fn long_fn(&self) -> i32 { … }
29:}
31:#[cfg(test)]
32:mod tests {
33:    #[test]
34:    fn checks_point() { … }
38:}
[outline; 38 lines, 20 elided — read ranges e.g. :1-7,24-28,35-37]
"
    );

    // Block bounds: collapsed imports not blocks; struct/impl/fn/doc-attr anchored cleanly.
    assert_eq!(block_end(src, Lang::Rust, 1), None);
    assert_eq!(block_end(src, Lang::Rust, 8), None);
    assert_eq!(block_end(src, Lang::Rust, 10), Some(16)); // first doc comment -> struct end
    assert_eq!(block_end(src, Lang::Rust, 11), None); // 2nd doc line -> None
    assert_eq!(block_end(src, Lang::Rust, 12), None); // middle attr -> None
    assert_eq!(block_end(src, Lang::Rust, 13), Some(16)); // struct header -> struct end
    assert_eq!(block_end(src, Lang::Rust, 14), None); // inner field -> None
    assert_eq!(block_end(src, Lang::Rust, 16), None); // closer -> None
    assert_eq!(block_end(src, Lang::Rust, 18), Some(29)); // impl
    assert_eq!(block_end(src, Lang::Rust, 19), Some(21)); // tiny fn
    assert_eq!(block_end(src, Lang::Rust, 23), Some(28)); // long fn
    assert_eq!(block_end(src, Lang::Rust, 31), Some(38)); // #[cfg(test)] mod tests

    // Innermost-first enclosing chain inside `long_fn` (line 24: `let a = self.x;`).
    let chain = enclosing_chain(src, Lang::Rust, 24);
    let kinds: Vec<&str> = chain.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "let_declaration",
            "block",
            "function_item",
            "declaration_list",
            "impl_item"
        ]
    );
    assert_eq!(chain[2].1, "pub fn long_fn(&self) -> i32 {");
    assert_eq!(chain[4].1, "impl Point {");

    assert!(!has_parse_errors(src, Lang::Rust));
    assert!(has_parse_errors("fn broken( {\n", Lang::Rust));
}

#[test]
fn rust_inner_trivia_and_orphan_doc_do_not_attach() {
    let src = "\
//! Module doc
#![allow(dead_code)]
fn one() {
    let x = 1;
}

/// Orphan doc

fn two() {
    let y = 2;
}
";
    assert_eq!(block_end(src, Lang::Rust, 1), None);
    assert_eq!(block_end(src, Lang::Rust, 2), None);
    assert_eq!(block_end(src, Lang::Rust, 3), Some(5));
    assert_eq!(block_end(src, Lang::Rust, 7), None);
    assert_eq!(block_end(src, Lang::Rust, 9), Some(11));
}

#[test]
fn typescript_and_tsx_work() {
    let ts_src = "\
import { a } from './a';
import { b } from './b';

export const VERSION = '1.0';

export interface Config {
  host: string;
  port: number;
}

/**
 * Greets a user.
 */
export class Greeter {
  greet(name: string): string {
    const a = name.trim();
    const b = a.toUpperCase();
    const c = `Hi, ${b}`;
    return c;
  }
}

export const sum = (a: number, b: number): number => {
  return a + b;
};
";
    let out = outline(ts_src, Lang::TypeScript);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:import { a } from './a';
2:import { b } from './b';
4:export const VERSION = '1.0';
6:export interface Config {
7:  host: string;
8:  port: number;
9:}
11:/**
14:export class Greeter {
15:  greet(name: string): string { … }
21:}
23:export const sum = (a: number, b: number): number => {
24:  return a + b;
25:};
[outline; 25 lines, 11 elided — read ranges e.g. :12-13,16-20]
"
    );
    assert_eq!(block_end(ts_src, Lang::TypeScript, 11), Some(21)); // JSDoc -> class end
    assert_eq!(block_end(ts_src, Lang::TypeScript, 14), Some(21)); // export class
    assert_eq!(block_end(ts_src, Lang::TypeScript, 15), Some(20)); // method
    assert_eq!(block_end(ts_src, Lang::TypeScript, 23), Some(25)); // arrow fn

    let chain = enclosing_chain(ts_src, Lang::TypeScript, 16);
    assert!(
        chain
            .iter()
            .any(|(k, op)| k == "method_definition" && op.starts_with("greet("))
    );
    assert!(
        chain
            .iter()
            .any(|(k, op)| k == "class_declaration" && op == "class Greeter {")
    );
    let m_idx = chain.iter().position(|(k, _)| k == "method_definition").unwrap();
    let c_idx = chain.iter().position(|(k, _)| k == "class_declaration").unwrap();
    assert!(m_idx < c_idx);

    assert!(!has_parse_errors(ts_src, Lang::TypeScript));
    assert!(has_parse_errors("export function ( {", Lang::TypeScript));

    let tsx_src = "\
import React from 'react';

export function Badge({ label }: { label: string }) {
  const upper = label.toUpperCase();
  const trimmed = upper.trim();
  const text = `[${trimmed}]`;
  return <span>{text}</span>;
}
";
    let tsx_out = outline(tsx_src, Lang::Tsx);
    assert_outline_partition(&tsx_out);
    assert!(
        tsx_out
            .text
            .contains("3:export function Badge({ label }: { label: string }) { … }")
    );
    assert_eq!(block_end(tsx_src, Lang::Tsx, 3), Some(8));
    assert!(!has_parse_errors(tsx_src, Lang::Tsx));
    assert!(has_parse_errors("export function X() { return <div>; }", Lang::Tsx));
}

#[test]
fn javascript_works() {
    let src = "\
import a from 'a';
import b from 'b';
import c from 'c';
import d from 'd';
import e from 'e';
import f from 'f';

const PORT = 8080;

class Server {
  start() {
    const x = 1;
    const y = 2;
    const z = 3;
    return x + y + z;
  }
}
";
    let out = outline(src, Lang::JavaScript);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1-6:import … (6 lines)
8:const PORT = 8080;
10:class Server {
11:  start() { … }
17:}
[outline; 17 lines, 13 elided — read ranges e.g. :1-7,12-16]
"
    );
    assert_eq!(block_end(src, Lang::JavaScript, 10), Some(17));
    assert_eq!(block_end(src, Lang::JavaScript, 11), Some(16));
    let chain = enclosing_chain(src, Lang::JavaScript, 12);
    let m_idx = chain.iter().position(|(k, _)| k == "method_definition").unwrap();
    let c_idx = chain.iter().position(|(k, _)| k == "class_declaration").unwrap();
    assert!(m_idx < c_idx);
    assert!(!has_parse_errors(src, Lang::JavaScript));
    assert!(has_parse_errors("function broken( {", Lang::JavaScript));
}

#[test]
fn python_works() {
    let src = "\
import os
import sys
import json
import math
import time
import pathlib

MAX_RETRIES = 3

@cache
@staticmethod
def compute(x):
    a = x + 1
    b = a * 2
    c = b - 3
    return c

class Worker:
    def quick(self):
        return 1
";
    let out = outline(src, Lang::Python);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1-6:import … (6 lines)
8:MAX_RETRIES = 3
10:@cache
11:@staticmethod
12:def compute(x): { … }
18:class Worker:
19:    def quick(self):
20:        return 1
[outline; 20 lines, 13 elided — read ranges e.g. :1-7,13-17]
"
    );

    assert_eq!(block_end(src, Lang::Python, 10), Some(16)); // first decorator -> fn end
    assert_eq!(block_end(src, Lang::Python, 11), None); // second decorator -> None
    assert_eq!(block_end(src, Lang::Python, 12), Some(16)); // def compute
    assert_eq!(block_end(src, Lang::Python, 18), Some(20)); // class Worker

    let chain = enclosing_chain(src, Lang::Python, 20);
    let f_idx = chain.iter().position(|(k, _)| k == "function_definition").unwrap();
    let c_idx = chain.iter().position(|(k, _)| k == "class_definition").unwrap();
    assert!(f_idx < c_idx);
    assert_eq!(chain[f_idx].1, "def quick(self):");
    assert_eq!(chain[c_idx].1, "class Worker:");

    assert!(!has_parse_errors(src, Lang::Python));
    assert!(has_parse_errors("def broken(:\n    pass\n", Lang::Python));
}

#[test]
fn go_works() {
    let src = "\
package main

import (
\t\"fmt\"
\t\"io\"
\t\"os\"
\t\"strings\"
\t\"time\"
)

const MaxItems = 10

type Point struct {
\tX int
\tY int
}

// Compute adds coordinates.
// More details.
func (p Point) Compute(z int) int {
\ta := p.X + z
\tb := p.Y + z
\tc := a + b
\treturn c
}
";
    let out = outline(src, Lang::Go);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:package main
3-9:import … (7 lines)
11:const MaxItems = 10
13:type Point struct {
14:\tX int
15:\tY int
16:}
18:// Compute adds coordinates.
20:func (p Point) Compute(z int) int { … }
[outline; 25 lines, 17 elided — read ranges e.g. :2-10,21-25]
"
    );

    assert_eq!(block_end(src, Lang::Go, 3), Some(9)); // multi-line import
    assert_eq!(block_end(src, Lang::Go, 13), Some(16)); // struct
    assert_eq!(block_end(src, Lang::Go, 18), Some(25)); // first Go doc comment -> method end
    assert_eq!(block_end(src, Lang::Go, 19), None); // 2nd doc line
    assert_eq!(block_end(src, Lang::Go, 20), Some(25)); // method

    let chain = enclosing_chain(src, Lang::Go, 21);
    assert!(
        chain
            .iter()
            .any(|(k, op)| k == "method_declaration" && op.starts_with("func (p Point) Compute"))
    );

    assert!(!has_parse_errors(src, Lang::Go));
    assert!(has_parse_errors("package main\nfunc broken( {\n", Lang::Go));
}

#[test]
fn json_works() {
    let src = "\
{
  \"name\": \"mc\",
  \"scripts\": {
    \"build\": \"cargo build\",
    \"test\": \"cargo test\",
    \"fmt\": \"cargo fmt\",
    \"lint\": \"cargo clippy\"
  },
  \"version\": \"0.1.0\"
}
";
    let out = outline(src, Lang::Json);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:{
2:  \"name\": \"mc\",
3:  \"scripts\": { … }
9:  \"version\": \"0.1.0\"
10:}
[outline; 10 lines, 5 elided — read ranges e.g. :4-8]
"
    );
    assert_eq!(block_end(src, Lang::Json, 1), Some(10));
    assert_eq!(block_end(src, Lang::Json, 3), Some(8));
    assert_eq!(block_end(src, Lang::Json, 4), None);

    let chain = enclosing_chain(src, Lang::Json, 5);
    let pair_idx = chain
        .iter()
        .position(|(k, op)| k == "pair" && op.starts_with("\"test\""))
        .unwrap();
    let scripts_idx = chain
        .iter()
        .position(|(k, op)| k == "pair" && op.starts_with("\"scripts\""))
        .unwrap();
    assert!(pair_idx < scripts_idx);

    assert!(!has_parse_errors(src, Lang::Json));
    assert!(has_parse_errors("{\"a\": }", Lang::Json));
}

#[test]
fn toml_works() {
    let src = "\
edition = \"2024\"

[package]
name = \"mc\"
version = \"0.1.0\"

[dependencies]
a = \"1\"
b = \"2\"
c = \"3\"
d = \"4\"
e = \"5\"
";
    let out = outline(src, Lang::Toml);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:edition = \"2024\"
3:[package]
4:name = \"mc\"
5:version = \"0.1.0\"
7:[dependencies]
…
[outline; 12 lines, 7 elided — read ranges e.g. :8-12]
"
    );
    assert_eq!(block_end(src, Lang::Toml, 3), Some(5));
    assert_eq!(block_end(src, Lang::Toml, 7), Some(12));
    assert_eq!(block_end(src, Lang::Toml, 8), None);

    let chain = enclosing_chain(src, Lang::Toml, 9);
    assert!(chain.iter().any(|(k, op)| k == "table" && op == "[dependencies]"));

    assert!(!has_parse_errors(src, Lang::Toml));
    assert!(has_parse_errors("[package\nname = \n", Lang::Toml));
}

#[test]
fn markdown_works() {
    let src = "\
# Top

Intro paragraph.

## Sub A

Line 1.
Line 2.

## Sub B

Detail.

# End
";
    let out = outline(src, Lang::Markdown);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:# Top
…
5:## Sub A
…
10:## Sub B
…
14:# End
[outline; 14 lines, 10 elided — read ranges e.g. :2-4,6-9,11-13]
"
    );

    // Headings run to next heading of equal or higher level.
    assert_eq!(block_end(src, Lang::Markdown, 1), Some(12)); // `# Top` covers Sub A & Sub B up to `# End`
    assert_eq!(block_end(src, Lang::Markdown, 5), Some(8)); // `## Sub A` stops before `## Sub B`
    assert_eq!(block_end(src, Lang::Markdown, 10), Some(12)); // `## Sub B` stops before `# End`
    assert_eq!(block_end(src, Lang::Markdown, 14), None); // lone trailing heading

    let chain = enclosing_chain(src, Lang::Markdown, 7);
    assert!(chain.iter().any(|(k, op)| k == "section" && op == "## Sub A"));
    assert!(chain.iter().any(|(k, op)| k == "section" && op == "# Top"));
    let sub_idx = chain
        .iter()
        .position(|(k, op)| k == "section" && op == "## Sub A")
        .unwrap();
    let top_idx = chain
        .iter()
        .position(|(k, op)| k == "section" && op == "# Top")
        .unwrap();
    assert!(sub_idx < top_idx);

    assert!(!has_parse_errors(src, Lang::Markdown));
}

#[test]
fn bash_works() {
    let src = "\
#!/usr/bin/env bash
source ./a.sh
source ./b.sh

APP_ENV=prod

run_task() {
  echo \"1\"
  echo \"2\"
  echo \"3\"
  echo \"4\"
}
";
    let out = outline(src, Lang::Bash);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
…
2:source ./a.sh
3:source ./b.sh
5:APP_ENV=prod
7:run_task() { … }
[outline; 12 lines, 8 elided — read ranges e.g. :8-12]
"
    );
    assert_eq!(block_end(src, Lang::Bash, 7), Some(12));
    assert_eq!(block_end(src, Lang::Bash, 8), None);
    let chain = enclosing_chain(src, Lang::Bash, 8);
    assert!(
        chain
            .iter()
            .any(|(k, op)| k == "function_definition" && op == "run_task() {")
    );
    assert!(!has_parse_errors(src, Lang::Bash));
    assert!(has_parse_errors("foo() {\n  echo hi\n", Lang::Bash));
}

#[test]
fn c_and_cpp_work() {
    let c_src = "\
#include <stdio.h>
#define MAX 16

struct Pair {
  int a;
  int b;
};

int calc(int x) {
  int a = x + 1;
  int b = a * 2;
  int c = b - 3;
  return c;
}
";
    let c_out = outline(c_src, Lang::C);
    assert_outline_partition(&c_out);
    assert_eq!(
        c_out.text,
        "\
1:#include <stdio.h>
2:#define MAX 16
4:struct Pair {
5:  int a;
6:  int b;
7:};
9:int calc(int x) { … }
[outline; 14 lines, 7 elided — read ranges e.g. :10-14]
"
    );
    assert_eq!(block_end(c_src, Lang::C, 4), Some(7));
    assert_eq!(block_end(c_src, Lang::C, 9), Some(14));
    assert!(!has_parse_errors(c_src, Lang::C));
    assert!(has_parse_errors("int f( {", Lang::C));

    let cpp_src = "\
#include <vector>

namespace app {
class Box {
public:
  int area() {
    int w = 2;
    int h = 3;
    int r = w * h;
    return r;
  }
};
}
";
    let cpp_out = outline(cpp_src, Lang::Cpp);
    assert_outline_partition(&cpp_out);
    assert!(cpp_out.text.contains("3:namespace app {"));
    assert!(cpp_out.text.contains("4:class Box {"));
    assert!(cpp_out.text.contains("6:  int area() { … }"));
    assert_eq!(block_end(cpp_src, Lang::Cpp, 3), Some(13));
    assert_eq!(block_end(cpp_src, Lang::Cpp, 4), Some(12));
    assert_eq!(block_end(cpp_src, Lang::Cpp, 6), Some(11));

    let chain = enclosing_chain(cpp_src, Lang::Cpp, 7);
    let fn_idx = chain.iter().position(|(k, _)| k == "function_definition").unwrap();
    let cls_idx = chain.iter().position(|(k, _)| k == "class_specifier").unwrap();
    let ns_idx = chain.iter().position(|(k, _)| k == "namespace_definition").unwrap();
    assert!(fn_idx < cls_idx && cls_idx < ns_idx);

    assert!(!has_parse_errors(cpp_src, Lang::Cpp));
    assert!(has_parse_errors("class C { void f( };", Lang::Cpp));
}

#[test]
fn yaml_works() {
    let src = "\
name: demo
services:
  web:
    image: nginx
    ports:
      - \"80:80\"
      - \"443:443\"
  db:
    image: postgres
    restart: always
";
    let out = outline(src, Lang::Yaml);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "\
1:name: demo
2:services:
3:  web:
…
8:  db:
9:    image: postgres
10:    restart: always
[outline; 10 lines, 4 elided — read ranges e.g. :4-7]
"
    );
    assert_eq!(block_end(src, Lang::Yaml, 2), Some(10));
    assert_eq!(block_end(src, Lang::Yaml, 3), Some(7));
    assert_eq!(block_end(src, Lang::Yaml, 8), Some(10));

    let chain = enclosing_chain(src, Lang::Yaml, 4);
    assert!(chain.iter().any(|(k, op)| k == "block_mapping_pair" && op == "web:"));
    assert!(
        chain
            .iter()
            .any(|(k, op)| k == "block_mapping_pair" && op == "services:")
    );

    assert!(!has_parse_errors(src, Lang::Yaml));
    assert!(has_parse_errors("a: [1, 2\n", Lang::Yaml));
}

#[test]
fn crlf_and_empty_inputs_behave_cleanly() {
    let crlf = "fn a() {\r\n    let x = 1;\r\n    let y = 2;\r\n    let z = 3;\r\n    let w = 4;\r\n}\r\n";
    let out = outline(crlf, Lang::Rust);
    assert_outline_partition(&out);
    assert_eq!(
        out.text,
        "1:fn a() { … }\n[outline; 6 lines, 5 elided — read ranges e.g. :2-6]\n"
    );
    assert_eq!(block_end(crlf, Lang::Rust, 1), Some(6));
    assert!(!has_parse_errors(crlf, Lang::Rust));

    let empty_out = outline("", Lang::Rust);
    assert_outline_partition(&empty_out);
    assert_eq!(empty_out.text, "[outline; 0 lines, 0 elided]\n");
    assert_eq!(block_end("", Lang::Rust, 1), None);
    assert!(enclosing_chain("", Lang::Rust, 1).is_empty());
    assert!(!has_parse_errors("", Lang::Rust));
}
