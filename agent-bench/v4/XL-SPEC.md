# agent-bench v4 — "AegisWS" x86-64 NASM Assembly: shared rules for all workers

`target/` is a pure **x86-64 NASM assembly** project for **AegisWS**, a modular WebSocket + TLS 1.3 +
on-the-fly re-encryption server. It is the codebase a token benchmark for coding agents runs against,
so it must be large (**~35–45k LOC of NASM in `src/` + ~8–12k LOC in `tests/`, ~45–55k LOC total**),
realistic, coherent, and idiomatic systems assembly — not generated filler or macro soup.

---

## 1. Platform, ISA, and Dual-ABI Architecture

1. **ISA Baseline:** **x86-64 + SSE2 only** (no AVX, AVX2, AVX-512, AES-NI, SHA-NI, BMI2, or RDSEED).
   Every module must execute cleanly on any baseline x86-64 CPU / VM on both Windows and Linux.
2. **Assembler:** NASM (`-f win64` on Windows, `-f elf64` on Linux).
3. **Zero C runtime / zero external dependencies:**
   - All source files (`src/`) and all test files (`tests/`) are written in **pure NASM**.
   - On **Linux (`elf64`)**, `core/sys_linux.asm` uses direct `syscall` instructions (`sys_write`, `sys_exit`,
     `sys_mmap`, `sys_munmap`, and optional `sys_socket`/`sys_bind`/`sys_listen`/`sys_accept`/`sys_recvfrom`/`sys_sendto`/`sys_close`).
   - On **Windows (`win64`)**, `core/sys_win64.asm` imports only `kernel32.dll` (`GetStdHandle`, `WriteFile`,
     `ExitProcess`, `VirtualAlloc`, `VirtualFree`, `QueryPerformanceCounter`) and optionally `ws2_32.dll` for the
     live TCP server binary.
4. **Dual-ABI Calling Convention (`core/abi.inc`):**
   - **Canonical internal convention:** All internal/cross-module calls follow **System V AMD64 argument passing**
     (`rdi, rsi, rdx, rcx, r8, r9`, return in `rax`, optional second return in `rdx`).
   - **Cross-ABI entrypoints:** Public functions exported across modules or called via function pointers use
     `core/abi.inc` macros (`API_BEGIN`, `API_END`, `API_CALL`) **or** strictly honor the target platform ABI
     selected via `__OUTPUT_FORMAT__` (`win64` vs `elf64`).
   - **Rule for workers:** `core/abi.inc` provides clean, transparent macros:
     - `PROLOGUE` / `EPILOGUE` for stack frame + 16-byte alignment + callee-saved register preservation
       (`rbx, rbp, r12..r15` on both platforms, plus `rdi, rsi, xmm6..xmm15` when `__OUTPUT_FORMAT__ == win64` if clobbered).
     - `ARG0`..`ARG5` aliases or `WIN64_MAP_ARGS` at public entrypoints so the function body uses consistent
       register names without unreadable macro clutter.
     - On `win64`, every `call` to a Windows API or public ABI function MUST maintain **16-byte `rsp` alignment**
       before `call` and allocate **32 bytes of shadow space** (`sub rsp, 32`) above any stack arguments.
     - Never rely on the SysV 128-byte red zone (`[rsp - ...]`) in any dual-ABI code; always adjust `rsp` explicitly.

---

## 2. Repository Layout

```text
target/
  build.py                  # Cross-platform NASM + LLD/LD incremental builder & test runner
  Makefile                  # Thin Linux/macOS/MSYS2 wrapper calling build.py
  build.ps1                 # Thin Windows PowerShell wrapper calling build.py
  core/                     # READ-ONLY for module workers
    abi.inc                 # Win64/SysV dual-ABI macros, alignment & callee-saved helpers
    types.inc               # Shared structs (slice, ringbuf, key_ctx, tls_cfg, ws_frame, mux_msg)
    errors.inc              # Canonical negative error codes (AEGIS_OK = 0, AEGIS_ERR_* < 0)
    test.inc                # Pure-NASM test macros (TEST_SUITE, TEST_CASE, ASSERT_EQ, ASSERT_MEM_EQ)
    vtable.inc              # Module registration & vtable structs for end-to-end wiring
    sys_win64.asm           # Windows kernel32 (+ optional ws2_32) wrappers
    sys_linux.asm           # Linux syscall wrappers
    mem.asm                 # memcpy, memset, memmove, consttime_eq, zeroize, bswap helpers
    ringbuf.asm             # Byte ring buffer (init, read, write, peek, consume, wrap, reset)
    arena.asm               # Bump/region arena allocator backed by sys_alloc_pages
  src/
    crypto_hash/            # w1: SHA-256, SHA-1, HMAC-SHA256, HKDF
    crypto_kex/             # w2: Curve25519 / X25519 + Ed25519
    crypto_aead/            # w3: ChaCha20-Poly1305 + AES-128-GCM
    tls_record/             # w4: TLS 1.3 record layer, sequence/nonce, padding, KeyUpdate
    tls_handshake/          # w5: TLS 1.3 handshake state machine, extensions, transcript, alerts
    http_upgrade/           # w6: HTTP/1.1 parser, Base64, Sec-WebSocket-Accept, upgrade builder
    ws_frame/               # w7: RFC 6455 framing, SSE2/qword masking, UTF-8, fragmentation
    ws_compress/            # w8: RFC 7692 permessage-deflate (LZ77 + static/dynamic Huffman)
    reencrypt/              # w9: On-the-fly streaming re-encryption & epoch/cipher transcryptor
    server_mux/             # w10: Room pub/sub router, rate limiter, backpressure, event loop
    server/                 # Integration wiring + optional live TCP loopback server CLI
  tests/
    <module>/               # Standalone pure-NASM test executables per module
    integration/            # End-to-end TLS + WebSocket + re-encryption + server_mux tests
```

---

## 3. Shared Data Contracts (`target/core/`) — Read-only for workers

All workers MUST read `target/core/*.inc` and `target/core/*.asm` first before writing any code.
Key shared types defined in `core/types.inc` and `core/errors.inc`:

- **`aegis_slice`** (16 bytes): `{ ptr: dq, len: dq }`
- **`aegis_buf`** (32 bytes): `{ ptr: dq, len: dq, cap: dq, flags: dq }`
- **`aegis_ring`** (48 bytes): `{ base: dq, cap: dq, head: dq, tail: dq, count: dq, high_water: dq }`
  (power-of-two capacity; wrap via `and idx, mask`)
- **`aegis_cipher_id`**:
  - `AEGIS_CIPHER_NONE = 0`
  - `AEGIS_CIPHER_CHACHA20_POLY1305 = 1`
  - `AEGIS_CIPHER_AES_128_GCM = 2`
- **`aegis_key_material`** (128 bytes): `{ cipher_id: dd, epoch: dd, key[32]: db, iv[12]: db, seq: dq, limit: dq, flags: dq, ... }`
- **`aegis_status` (`rax` return convention):**
  - `>= 0`: success (bytes consumed/written or `AEGIS_OK = 0`)
  - `< 0`: negative error code from `core/errors.inc` (e.g., `AEGIS_ERR_INVAL`, `AEGIS_ERR_NOMEM`,
    `AEGIS_ERR_AGAIN`, `AEGIS_ERR_BAD_MAC`, `AEGIS_ERR_OVERFLOW`, `AEGIS_ERR_PROTOCOL`,
    `AEGIS_ERR_UTF8`, `AEGIS_ERR_SEQ_LIMIT`, `AEGIS_ERR_BACKPRESSURE`, `AEGIS_ERR_ALERT`).
- **`aegis_rng_fn` / `aegis_clock_fn`:** deterministic callbacks passed via context structs. No module
  calls OS wall-clock or OS RNG inside protocol/crypto logic.

---

## 4. Hard Rules for Workers

1. **Ownership:** Write ONLY inside your two directories `target/src/<yours>/` and `target/tests/<yours>/`.
   Never modify `core/`, `build.py`, `src/server/`, other modules, or this spec.
2. **Zero external dependencies:** Pure NASM only. Do not shell out, do not link libc or external `.lib`/`.so`
   beyond what `core/sys_*.asm` already provides.
3. **No git mutations:** Never run `git commit`, `git checkout`, `git reset`, `git stash`, or `git branch`.
4. **Never truncate or stub:** Never delete, rename, or truncate existing files to shorten them; never emit
   `ret` stubs or dummy passes to silence failures.
5. **Code quality & structure:**
   - Begin each module with `target/src/<yours>/info.asm` containing a clear module header comment describing
     its file map, public symbols, struct layouts, and register/ABI contracts, plus an exported
     `<mod>_component_info` function returning a static metadata struct pointer.
   - Split logic cleanly into cohesive files of roughly **250–650 lines** each (`.inc` struct/constant headers +
     `.asm` implementation files).
   - Document every exported symbol with a header block specifying: **Purpose, Inputs (SysV / `abi.inc`),
     Return (`rax`), Clobbered registers, Stack requirements**.
   - Use **constant-time primitives** (`consttime_eq`, `cswap`, branchless masking) for all secret-dependent
     comparisons, MAC checks, padding checks, and curve ladders.
   - Zeroize temporary key/nonce stack buffers before function return where secrets are handled.
   - In `.bss` sections, always use `alignb` (e.g. `alignb 16`), never `align`, to avoid initialized-BSS warnings under `nasm -Wall`.
   - Put `default rel` at the top of every `.asm` file (or use `[rel sym]`) so all data references are RIP-relative on both Win64 and ELF64.
6. **Tests (`target/tests/<yours>/`):**
   - Use `core/test.inc` macros (`TEST_SUITE_BEGIN`, `TEST_RUN`, `TEST_SUITE_END`, `ASSERT_EQ`, `ASSERT_NE`, `ASSERT_LT`, `ASSERT_GE`, `ASSERT_MEM_EQ`).
   - Include official RFC/NIST test vectors where applicable (RFC 8439, RFC 7748, RFC 8032, RFC 8446, RFC 6455,
     RFC 7692, NIST FIPS 180-4 / SP 800-38D), plus boundary, streaming-fragment, error-path, and ABI-register
     preservation tests (verifying callee-saved registers `rbx, rbp, r12..r15`, and `rdi, rsi, xmm6..xmm15` on Win64,
     are intact across calls!).
   - `python3 build.py build <yours>` must assemble and link with **0 errors and 0 warnings** (`nasm -Wall`), and
     `python3 build.py test <yours>` must be 100% green.
7. **Size target:** Each worker module must reach **~3,500–4,500 lines of NASM in `src/<yours>/`** and
   **~800–1,200 lines of NASM in `tests/<yours>/`** (**~4,500–5,500 lines total per worker**).
   No generated giant lookup-table padding beyond standard crypto tables (e.g., SHA-256 `K[64]`, AES S-box/Te tables,
   CRC32/Deflate fixed Huffman tables). Real algorithmic and protocol code only.
8. **Determinism:** No wall-clock time, no OS randomness without caller-provided callback/seed, no threads,
   no disk/network I/O inside the 10 core modules (all I/O goes through caller-provided `aegis_buf` / `aegis_ring`
   descriptors; only `src/server/` binds real sockets).
9. **Build hygiene:** Always build/test only your own module during development:
   `python3 build.py test <yours>`. Write files in substantial, complete modules to avoid tiny incremental edits.
