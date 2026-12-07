# agent-bench v4: x86-64 NASM Assembly „AegisWS“ / x86-64 NASM Assembly "AegisWS"

> **Status: Design specification (`XL-SPEC.md`, `XL-w1..w10.md`, `tasks/01..10.md`, `solutions/NOTES.md`) — pending review before assembly implementation.**

**Zweck (DE).** v4 des Token-Benchmarks für Coding-Agents (omp, Claude Code, Codex, aider, **mc**):
dieselbe Idee wie v1–v3 (10 Aufgaben steigender Schwierigkeit, versteckte Checks, Referenzlösungen), diesmal in reinem
**x86-64 NASM Assembly** ohne C-Laufzeitharness. Das Projekt **AegisWS** ist ein modularer WebSocket-Server mit
TLS-1.3-Verschlüsselung, `permessage-deflate`, On-the-fly-Re-Encryption (live `KeyUpdate`-Epoch-Rotation sowie
Streaming-Transkryptor zwischen Sessions/Cipher-Suites) und Multi-Room-Pub/Sub-Router.

Die Codebasis ist absichtlich größer als ein 320k-Kontextfenster (~35–45k LOC Assembly in `src/` + ~8–12k LOC
NASM-Tests, ≈45–55k LOC gesamt): präzises Suchen gewinnt, ungenaues Lesen kostet Tokens. Ähnlich aufgebaute Routinen
in Geschwistermodulen (SHA-1 vs. SHA-256 vs. HKDF, ChaCha20-Poly1305 vs. AES-128-GCM, Bit-Reader im TLS-Record vs.
Deflate-Decoder, mehrfache Ringpuffer- und Masking-Pfade, Win64- vs. SysV-ABI-Prologe) dienen als natürliche Distraktoren.

**Purpose (EN).** v4 of the coding-agent token benchmark: same methodology as v1–v3 (10 tasks, hidden checks,
reference patches) in pure **x86-64 NASM Assembly** (zero C test harness). **AegisWS** is a WebSocket + TLS 1.3 +
on-the-fly re-encryption server designed for dual-ABI execution (**Windows `win64`** and **Linux `elf64`**) using
baseline x86-64 + SSE2 instructions.

Roadmap: v1 = TypeScript (`shopkeep`), v2 = Rust (`depot`), v3 = C#/.NET (`MiniSql`), **v4 = x86-64 NASM Assembly (`AegisWS`)**.

## Geplanter Aufbau / planned layout

| Pfad / path | Inhalt / contents |
|---|---|
| `target/` | Reines x86-64-NASM-Projekt (`build.py` + `Makefile` / `build.ps1`), keine externen Libraries. **~35–45k LOC NASM in `src/`** (+ ~8–12k LOC NASM-Tests), Baseline x86-64 + SSE2. Read-only `core/` (`abi.inc`, `types.inc`, `errors.inc`, `test.inc`, `sys_win64.asm`, `sys_linux.asm`, `mem.asm`, `ringbuf.asm`, `arena.asm`, `vtable.inc`) + 10 Module (`crypto_hash`, `crypto_kex`, `crypto_aead`, `tls_record`, `tls_handshake`, `http_upgrade`, `ws_frame`, `ws_compress`, `reencrypt`, `server_mux`) + verdrahtetes `server/`-Binary (inkl. optionalem TCP-Loopback-Modus). |
| `tasks/NN.md` | Die 10 Aufgaben mit Frontmatter (`id`, `title`, `difficulty`, `category`, `checks`). Nur der Text unter dem Frontmatter geht an den Agenten. / Only the body goes to the agent. |
| `checks/NN/` | Versteckte NASM-Tests, Pfade gespiegelt zu `target/` (z. B. `checks/04/tests/tls_record/hidden_04.asm`); werden erst nach dem Agenten hineinkopiert. / Hidden tests, copied into `target/` after the agent. |
| `solutions/NN.patch` | Referenzlösungen (`patch -p1` in `target/`); `solutions/NOTES.md` beschreibt Bug, ABI-/Register-Details und Fix je Aufgabe. |
| `bench/verify-tasks.sh` | Selbsttest ohne Tokens: Basis-Suite grün, versteckte Checks scheitern auf der Basis, Lösung lässt sich anwenden, mit Lösung alles grün. |
| `XL-SPEC.md`, `XL-wN.md` | Bauanleitung und Modulverträge für die 10 parallelen Worker. |

## Die 10 Aufgaben / the 10 tasks

Die Aufgaben verbinden reale Protokoll-/Krypto-Logik mit gezielten x86-64-Assembly-Fehlerklassen (Callee-Saved-Register-Clobber,
Win64/SysV-Stack-Alignment, Carry-Chain `adc`/`sbb`, Sign- vs. Zero-Extension `movsxd`/`mov`, SSE2-Tail-Loops, `bswap`-Endianness):

| # | Modul / module | Aufgabe / task | Schw. | Art |
|---|---|---|---|---|
| 01 | `crypto_hash` | HMAC-SHA256-Schlüssel > 64 Byte & SHA-256-56-Byte-Boundary-Padding (Bitlängen-Overflow / Register-Clobber) | 2 | bugfix |
| 02 | `crypto_kex` | X25519-Carry-Propagation in `fe_reduce` & konstantzeitliches `cswap` (`xor` löscht `CF` in `sbb`-Kette) | 3 | bugfix |
| 03 | `crypto_aead` | Poly1305-Finalreduktion (`2^130 - 5`) & AES-128-GCM-GHASH für Nonce-Längen ≠ 12 Byte | 3 | bugfix |
| 04 | `tls_record` | TLS-1.3-Record-Nonce-`seq` (`bswap` fehlt / Little-Endian) & Inner-Content-Type-Scan bei `0x00`-Endbytes | 3 | bugfix |
| 05 | `tls_handshake` | TLS-1.3-`KeyUpdate` & `Finished`-Transcript-Reihenfolge (Win64 `xmm6`/`rbx`-Clobber über verschachtelten Call) | 3 | bugfix |
| 06 | `http_upgrade` | HTTP/1.1-WebSocket-Upgrade: Multi-Token-`Connection` (`keep-alive, Upgrade`), OWS-Trimming & `Sec-WebSocket-Accept` | 2 | bugfix |
| 07 | `ws_frame` | RFC-6455-SSE2-Masking-Unaligned-Tail, 64-Bit-Längen-MSB-Prüfung & Control-Frames mitten in fragmentierter UTF-8-Nachricht | 3 | bugfix |
| 08 | `ws_compress` | RFC-7692-`permessage-deflate`: Dynamic-Huffman-RLE (`16/17/18`) über Buffer-Refill & `no_context_takeover`-Reset | 3 | bugfix |
| 09 | `reencrypt` | On-the-fly-Re-Encryption bei `KeyUpdate`/Cipher-Switch (ChaCha20-Poly1305 ↔ AES-128-GCM) auf belegtem Outbound-Ringpuffer | 4 | bugfix |
| 10 | `server_mux` | Room-Broadcast-Backpressure (Slow-Client-Eviction mit Close `1008`, ohne Nachbarn zu blockieren) & Token-Bucket-Rate-Limit | 4 | bugfix/feature |

## Voraussetzungen & geplanter Ablauf / requirements & workflow

- **Assembler:** NASM ≥ 2.16 (getestet lokal gegen NASM 3.02)
- **Linker:**
  - Windows: LLVM `lld-link.exe` + Windows SDK (`kernel32.lib`, optional `ws2_32.lib` für Live-TCP-Binary)
  - Linux: `ld.lld` oder GNU `ld` (pure syscalls, keine libc)
- **Build & Test (geplant):**
  ```sh
  cd target
  python3 build.py build          # baut core + alle 10 Module + server-Binary
  python3 build.py test           # startet alle 10 Modul-Testsuites + Integrationstests
  python3 build.py test ws_frame  # einzelnes Modul bauen und testen
  ```
