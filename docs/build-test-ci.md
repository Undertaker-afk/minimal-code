# Build, test and CI

## Toolchain and workspace settings

- [rust-toolchain.toml](../rust-toolchain.toml): `stable`, components `rustfmt` and `clippy`.
- [Cargo.toml](../Cargo.toml): `resolver = "3"`, workspace package `version = "0.0.1"`, `edition = "2024"`,
  `license = "MIT OR Apache-2.0"`; `[workspace.lints.rust] unsafe_code = "warn"`; release profile `lto = "thin"`.
  Every crate opts into the workspace lints with `[lints] workspace = true`.
- [rustfmt.toml](../rustfmt.toml) holds formatting settings; [deny.toml](../deny.toml) holds dependency policy.

## Local commands

Run from the repository root:

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check                       # needs cargo-deny installed locally
```

Useful targeted runs:

```sh
cargo test -p mc-edit                  # edit engine (incl. proptests)
cargo test -p mc-agent                 # loop, budget, guards, scheduler, steering
cargo test -p mc-runtime               # UI-style session fixtures with scripted providers
cargo run -p mc-cli -- -p "Summarize README.md" --model <id>
cargo run -p mc-cli -- --tui --model <id>
cargo run --release -p mc-frontend -- --mock
cargo run -p mc-llm --example smoke    # manual provider smoke example
```

The GPUI app is sluggish in debug builds; its local notes recommend `--release`. Live provider commands need local
credentials configured outside the repository; the test suite does not — agent and runtime tests use
`mc_agent::testing::ScriptedProvider`, so `cargo test --workspace` is offline and deterministic.

## CI

[.github/workflows/ci.yml](../.github/workflows/ci.yml) runs on every push and pull request.

| Job | Runs on | Steps |
|---|---|---|
| `test` | `windows-latest`, `ubuntu-latest`, `macos-latest` (`fail-fast: false`) | checkout → Linux GUI apt dependencies (GPUI: fontconfig, freetype, xkbcommon, wayland, X11/XCB, Vulkan, ALSA, OpenSSL) → `dtolnay/rust-toolchain@stable` with rustfmt/clippy → `Swatinem/rust-cache@v2` → format → clippy → `cargo test --workspace` |
| `deny` | `ubuntu-latest` | checkout → `EmbarkStudios/cargo-deny-action@v2` |

[deny.toml](../deny.toml) denies yanked crates, allows a fixed permissive licence list (MIT, Apache-2.0, BSD,
ISC, MPL-2.0, Unicode-3.0, etc.), warns on multiple versions, wildcards, unknown registries and unknown git
sources. New third-party dependencies must satisfy that policy before CI will pass.

## Fuzzing

`crates/mc-patch/fuzz` is a separate cargo-fuzz crate (target `parse_patch`) for `mc_patch::parse`. It is not a
workspace member and is **not** run by CI. Maintainers run it with cargo-fuzz, for example
`cargo fuzz run parse_patch` from that directory. It needs the cargo-fuzz toolchain and is intentionally kept out of
the ordinary `cargo test --workspace` loop.

## Benchmarks

The prototype measurement scripts and their results are in [bench/prototype](../bench/prototype/README.md): read
format overhead, JSON escaping overhead, structural summaries, synthetic edit payloads and the 504-episode edit
benchmark. Method and caveats are in [PLAN.md §5](../PLAN.md#5-our-measurements).

An in-repo `mc-bench` crate with CI gates is **planned** ([§8.1](../PLAN.md#81-workspace-layout),
[§13.2](../PLAN.md#132-benchmark-suites-mc-bench)); it does not exist yet. Changes that affect tokens or
reliability should still come with measurements — see [contributing.md](contributing.md).

## Knowledge graph maintenance

[AGENTS.md](../AGENTS.md) documents the workflow. Install once with
`uv tool install "graphifyy[openai]"` (the package is `graphifyy`, double y), then:

```sh
graphify extract . --code-only --out .
graphify cluster-only . --no-viz --no-label
# or, with an OpenAI-compatible endpoint configured:
graphify extract . --backend openai --model "$OPENAI_MODEL" --token-budget 20000 --api-timeout 150 --out .
graphify cluster-only . --no-viz
git rev-parse HEAD   # compare with the "Graph Freshness" section of GRAPH_REPORT.md
```

Only `graph.json` and `GRAPH_REPORT.md` are committed; caches and HTML are gitignored. Never put credentials in the
commands or in generated output.
