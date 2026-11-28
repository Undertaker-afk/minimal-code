//! Symbol lookup and first-error positions for every language mc-syntax parses.

use mc_syntax::{Lang, LineRange, Symbol, SyntaxCache, find_symbols, first_parse_error, symbols};

fn one(src: &str, lang: Lang, query: &str) -> Symbol {
    let hits = find_symbols(src, lang, query).unwrap_or_else(|| panic!("{lang:?} did not parse"));
    assert_eq!(hits.len(), 1, "{query} in {lang:?}: {hits:?}");
    hits.into_iter().next().expect("one hit")
}

fn range(start: u32, end: u32) -> LineRange {
    LineRange { start, end }
}

#[test]
fn rust_qualified_method_and_negative_lookup() {
    let src = "\
mod app {
    pub struct Point {
        pub x: i32,
    }

    impl Point {
        pub fn long_fn(&self) -> i32 {
            let a = 1;
            let b = 2;
            let c = 3;
            a + b + c
        }
    }
}

fn apply_ops() {
    let x = 1;
}
";
    let method = one(src, Lang::Rust, "Point::long_fn");
    assert_eq!(method.kind, "method");
    assert_eq!(method.name, "long_fn");
    assert_eq!(method.qualified, "app::Point::long_fn");
    assert_eq!(method.range, range(7, 12));
    assert_eq!(method.depth, 2);
    assert_eq!(one(src, Lang::Rust, "Point.long_fn"), method);
    assert_eq!(one(src, Lang::Rust, "app::Point::long_fn"), method);
    assert_eq!(one(src, Lang::Rust, "long_fn").range, range(7, 12));

    let free = one(src, Lang::Rust, "apply_ops");
    assert_eq!(free.kind, "fn");
    assert_eq!(free.qualified, "apply_ops");
    assert_eq!(free.range, range(16, 18));
    assert_eq!(free.depth, 0);

    let points = find_symbols(src, Lang::Rust, "Point").unwrap();
    let kinds: Vec<_> = points.iter().map(|sym| sym.kind).collect();
    assert_eq!(kinds, vec!["struct", "impl"]);
    assert_eq!(points[0].range, range(2, 4));
    assert_eq!(points[1].range, range(6, 13));

    assert!(find_symbols(src, Lang::Rust, "Other::long_fn").unwrap().is_empty());
    assert!(find_symbols(src, Lang::Rust, "Long_fn").unwrap().is_empty());
    assert!(find_symbols(src, Lang::Rust, "").unwrap().is_empty());
    assert!(find_symbols(src, Lang::Rust, "Point::").unwrap().is_empty());
    assert!(symbols(src, Lang::Rust).unwrap().len() >= 4);
}

#[test]
fn typescript_javascript_and_tsx_symbols() {
    let ts = "\
export class Greeter {
  greet(name: string): string {
    return name;
  }
}

export const answer = 42;

export function hello(): number {
  return 1;
}
";
    let greet = one(ts, Lang::TypeScript, "Greeter.greet");
    assert_eq!(greet.kind, "method");
    assert_eq!(greet.qualified, "Greeter::greet");
    assert_eq!(greet.range, range(2, 4));
    assert_eq!(one(ts, Lang::TypeScript, "Greeter").kind, "class");
    assert_eq!(one(ts, Lang::TypeScript, "hello").kind, "fn");
    assert_eq!(one(ts, Lang::TypeScript, "hello").range, range(9, 11));
    assert_eq!(one(ts, Lang::TypeScript, "answer").kind, "const");

    let js = "\
class Server {
  start() {
    return 1;
  }
}

function boot() {
  return 2;
}
";
    assert_eq!(one(js, Lang::JavaScript, "Server::start").kind, "method");
    assert_eq!(one(js, Lang::JavaScript, "Server::start").range, range(2, 4));
    assert_eq!(one(js, Lang::JavaScript, "boot").range, range(7, 9));

    let tsx = "\
export function Badge(label: string) {
  return label;
}
";
    assert_eq!(one(tsx, Lang::Tsx, "Badge").kind, "fn");
    assert_eq!(one(tsx, Lang::Tsx, "Badge").range, range(1, 3));
}

#[test]
fn python_symbols_include_decorators() {
    let src = "\
MAX_RETRIES = 3

@cache
def compute(x):
    return x

class Worker:
    def quick(self):
        return 1
";
    let compute = one(src, Lang::Python, "compute");
    assert_eq!(compute.kind, "fn");
    assert_eq!(compute.range, range(3, 5));
    let quick = one(src, Lang::Python, "Worker::quick");
    assert_eq!(quick.kind, "method");
    assert_eq!(quick.qualified, "Worker::quick");
    assert_eq!(quick.range, range(8, 9));
    assert_eq!(one(src, Lang::Python, "Worker.quick"), quick);
    assert_eq!(one(src, Lang::Python, "Worker").kind, "class");
    assert_eq!(one(src, Lang::Python, "MAX_RETRIES").kind, "const");
    assert_eq!(one(src, Lang::Python, "MAX_RETRIES").range, range(1, 1));
}

#[test]
fn go_receiver_qualifies_the_method() {
    let src = "\
package main

type Point struct {
\tX int
}

func (p *Point) Compute(z int) int {
\treturn p.X + z
}

func main() {}
";
    let mains = find_symbols(src, Lang::Go, "main").unwrap();
    assert!(
        mains
            .iter()
            .any(|sym| sym.kind == "package" && sym.range == range(1, 1))
    );
    let point = one(src, Lang::Go, "Point");
    assert_eq!(point.kind, "struct");
    assert_eq!(point.range, range(3, 5));
    let method = one(src, Lang::Go, "Point::Compute");
    assert_eq!(method.kind, "method");
    assert_eq!(method.qualified, "Point::Compute");
    assert_eq!(method.range, range(7, 9));
    assert_eq!(one(src, Lang::Go, "Point.Compute"), method);
    let entry = find_symbols(src, Lang::Go, "main").unwrap();
    assert!(entry.iter().any(|sym| sym.kind == "fn" && sym.range == range(11, 11)));
}

#[test]
fn c_and_cpp_symbols() {
    let c_src = "\
struct Pair {
  int a;
  int b;
};

int calc(int x) {
  return x;
}
";
    assert_eq!(one(c_src, Lang::C, "Pair").kind, "struct");
    assert_eq!(one(c_src, Lang::C, "Pair").range, range(1, 4));
    assert_eq!(one(c_src, Lang::C, "calc").kind, "fn");
    assert_eq!(one(c_src, Lang::C, "calc").range, range(6, 8));

    let cpp = "\
namespace app {
class Box {
public:
  int area() {
    return 1;
  }
};
}
";
    let area = one(cpp, Lang::Cpp, "Box::area");
    assert_eq!(area.kind, "method");
    assert_eq!(area.qualified, "app::Box::area");
    assert_eq!(area.range, range(4, 6));
    assert_eq!(one(cpp, Lang::Cpp, "app::Box").kind, "class");
    assert_eq!(one(cpp, Lang::Cpp, "app").kind, "namespace");
}

#[test]
fn bash_json_toml_yaml_and_markdown_symbols() {
    let bash = "\
run_task() {
  echo 1
}
APP_ENV=prod
";
    assert_eq!(one(bash, Lang::Bash, "run_task").kind, "fn");
    assert_eq!(one(bash, Lang::Bash, "run_task").range, range(1, 3));
    assert_eq!(one(bash, Lang::Bash, "APP_ENV").kind, "var");
    assert_eq!(one(bash, Lang::Bash, "APP_ENV").range, range(4, 4));

    let json = "\
{
  \"scripts\": {
    \"build\": \"cargo build\"
  }
}
";
    assert_eq!(one(json, Lang::Json, "scripts").kind, "key");
    assert_eq!(one(json, Lang::Json, "scripts::build").name, "build");
    assert_eq!(one(json, Lang::Json, "scripts.build").qualified, "scripts::build");
    assert_eq!(one(json, Lang::Json, "scripts.build").range, range(3, 3));

    let toml = "\
[package]
name = \"mc\"

[dependencies]
serde = \"1\"
";
    assert_eq!(one(toml, Lang::Toml, "package").kind, "table");
    assert_eq!(one(toml, Lang::Toml, "package::name").kind, "key");
    assert_eq!(
        one(toml, Lang::Toml, "dependencies.serde").qualified,
        "dependencies::serde"
    );

    let yaml = "\
services:
  web:
    image: nginx
";
    assert_eq!(one(yaml, Lang::Yaml, "services").kind, "key");
    assert_eq!(one(yaml, Lang::Yaml, "services::web::image").name, "image");
    assert_eq!(
        one(yaml, Lang::Yaml, "services.web.image").qualified,
        "services::web::image"
    );

    let md = "\
# Top

## Sub A

text

# End
";
    let top = one(md, Lang::Markdown, "Top");
    assert_eq!(top.kind, "heading");
    assert_eq!(top.range.start, 1);
    let sub = one(md, Lang::Markdown, "Top::Sub A");
    assert_eq!(sub.qualified, "Top::Sub A");
    assert_eq!(sub.range.start, 3);
    assert!(top.range.end >= sub.range.start);
    assert_eq!(one(md, Lang::Markdown, "End").name, "End");
}

#[test]
fn first_parse_error_is_one_based_and_leftmost() {
    assert_eq!(first_parse_error("fn ok() {}\n", Lang::Rust), None);
    assert_eq!(first_parse_error("", Lang::Rust), None);

    // The broken item is an ERROR node that starts at the `fn` keyword.
    assert_eq!(first_parse_error("fn broken( {\n", Lang::Rust), Some((1, 1)));

    // `let x = ;` — the error node starts at `=` (1-based byte column 7), not at column 1.
    assert_eq!(first_parse_error("fn ok() {}\nlet x = ;\n", Lang::Rust), Some((2, 7)));

    let cases = [
        (Lang::TypeScript, "export function ( {"),
        (Lang::Tsx, "export function X() { return <div>; }"),
        (Lang::JavaScript, "function broken( {"),
        (Lang::Python, "def broken(:\n    pass\n"),
        (Lang::Go, "package main\nfunc broken( {\n"),
        (Lang::C, "int f( {"),
        (Lang::Cpp, "class C { void f( };"),
        (Lang::Bash, "foo() {\n  echo hi\n"),
        (Lang::Json, "{\"a\": }"),
        (Lang::Toml, "[package\nname = \n"),
        (Lang::Yaml, "a: [1, 2\n"),
        (Lang::Markdown, ""),
    ];
    for (lang, broken) in cases {
        if broken.is_empty() {
            assert_eq!(first_parse_error("# ok\n", lang), None, "{lang:?}");
            continue;
        }
        let found = first_parse_error(broken, lang);
        assert!(found.is_some(), "{lang:?} should report an error in {broken:?}");
        let (line, col) = found.unwrap();
        assert!(line >= 1 && col >= 1, "{lang:?} {line}:{col}");
    }
}

#[test]
fn symbol_lookup_uses_the_parse_cache() {
    let mut cache = SyntaxCache::new();
    let src = "fn apply_ops() {}\n";
    let hit = cache.find_symbols(src, Lang::Rust, "apply_ops").unwrap();
    assert_eq!(hit.len(), 1);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.first_parse_error(src, Lang::Rust), None);
    assert_eq!(cache.hits(), 1);
    assert!(cache.first_parse_error("fn bad( {\n", Lang::Rust).is_some());
}
