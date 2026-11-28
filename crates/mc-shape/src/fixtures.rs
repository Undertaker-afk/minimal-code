//! Hand-written captures used by the unit tests. Each one mimics a real
//! tool's output closely enough to exercise its compressor's decisions.

pub const CARGO_BUILD_NOISE: &str = "\
   Compiling mc-shape v0.0.1
    Checking mc-edit v0.0.1
 Downloading crates.io index
warning: unused variable: `y`
  --> src/lib.rs:7:9
   |
 7 |     let y = 3;
   |         ^ help: if this is intentional, prefix it with an underscore: `_y`
   |
error[E0308]: mismatched types
  --> src/main.rs:3:9
   |
 3 |     let x: i32 = \"hello\";
   |             ^^^^^^^^^ expected `i32`, found `&str`
   |
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.23s
";

pub const CARGO_TEST_FAIL: &str = "\
running 2 tests
test tests::add ... ok
test tests::add ... FAILED

failures:

---- tests::add stdout ----
thread 'tests::add' panicked at src/lib.rs:3:5:
assertion `left == right` failed
  left: 3
 right: 4

failures:
    tests::add

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";

pub const NEXTEST_FAIL: &str = "\
   Compiling mc-shape v0.0.1
    Finished test profile
     Running unittests
   STARTED tests::add
   PASS [   0.001s] mc-shape tests::ok
   FAIL [   0.002s] mc-shape tests::add

--- STDERR: mc-shape tests::add ---
panicked at src/lib.rs:3:5:
assertion `left == right` failed

Summary [  0.003s] 2 tests run: 1 passed, 1 failed (see failure)
";

pub const PYTEST_FAIL: &str = "\
============================= test session starts ==============================
platform win32 -- Python 3.12.0, pytest-8.0.0
collected 3 items

tests/test_math.py ...                                                   [100%]

=================================== FAILURES ===================================
_______________________________ test_add ________________________________

    def test_add():
>       assert add(1, 2) == 4
E       assert 3 == 4

tests/test_math.py:5: AssertionError
=========================== short test summary info ============================
FAILED tests/test_math.py::test_add - assert 3 == 4
1 failed, 2 passed in 0.12s
";

pub const JEST_FAIL: &str = "\
PASS src/ok.test.ts
FAIL src/math.test.ts
  ● adds numbers
    expect(received).toBe(expected)
    Expected: 4
    Received: 3
      at Object.<anonymous> (src/math.test.ts:4:18)

Test Suites: 1 failed, 1 passed, 2 total
Tests:       1 failed, 1 passed, 2 total
Snapshots:   0 total
Time:        1.23s
";

pub const TSC_DIAGS: &str = "\
src/a.ts(3,5): error TS2322: Type 'string' is not assignable to type 'number'.
src/a.ts(10,2): error TS1005: ',' expected.
src/b.ts(1,1): error TS2304: Cannot find name 'foo'.

Found 3 errors in 2 files.
";

pub const NPM_INSTALL: &str = "\
> mc-shape@0.0.1 test
> cargo test

added 42 packages, and audited 43 packages in 2s

38 packages are looking for funding
  run `npm fund` for details

npm ERR! missing script: test
";

pub const ANSI_PROGRESS: &str = "\
\u{1b}[?25l\u{1b}[2K\rDownloading mc-shape v0.0.1\u{1b}[2K\rDownloaded mc-shape v0.0.1\u{1b}]0;done\u{7}\n\
\u{1b}[31merror\u{1b}[0m: boom\n";

pub const SECRET_SAMPLES: &str = "\
AWS_KEY=AKIAIOSFODNN7EXAMPLE
TOKEN=ghp_1234567890abcdefghijklmnopqrstuvwxyzABCD
Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk
-----BEGIN RSA PRIVATE KEY-----
MIIEowIBAAKCAQEA9xJ2kLm4NpQrStUvWxYz0123456789abcdef
-----END RSA PRIVATE KEY-----
OPENAI_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz1234567890
DB_SECRET=aB3dEf7hIjKlMnOpQrStUvWxYz012345
";

pub const NORMAL_CODE: &str = "\
use std::collections::HashMap;

const API_URL: &str = \"https://example.com/v1/items\";
const MAX_RETRIES: usize = 3;

pub fn parse_line(line: &str) -> Option<(String, usize)> {
    let key = line.split('=').next()?;
    let token = format!(\"Bearer-placeholder-token\");
    let map: HashMap<String, usize> = HashMap::new();
    Some((key.to_string(), token.len() + map.len() + MAX_RETRIES))
}

// JWTs look like eyJxxx.eyJyyy.sig in docs; this is only a comment.
let sample = \"sk-not-a-real-key\";
";
