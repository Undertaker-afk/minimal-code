# Worker w7 — module `ws_frame`

Your directories: `target/src/ws_frame/` and `target/tests/ws_frame/` (currently stubs). You own them completely; write nothing else.

## Scope
RFC 6455 WebSocket Frame Parser, Serializer, SSE2/Qword Masking, Fragmentation Reassembler, and Streaming UTF-8 Validator in pure x86-64 + SSE2 NASM:

1. **Wire Header Decoder & Encoder (`ws_wire.asm`):**
   - Parse 2–14 byte RFC 6455 frame header (`FIN`, `RSV1..3`, `opcode`, `MASK`, 7-bit / 16-bit BE / 64-bit BE payload length, optional 4-byte masking key).
   - Strict RFC 6455 §5.2 validation:
     - Server inbound frames MUST have `MASK = 1` (reject unmasked client frames with protocol error `1002`); server outbound frames have `MASK = 0` (or masked when acting as relay/client).
     - Reject non-zero reserved `RSV` bits unless negotiated (e.g. `RSV1` allowed only when `permessage-deflate` is enabled and `opcode` is first data frame `0x1`/`0x2`).
     - Reject 64-bit lengths with **MSB bit 63 set** (`>= 2^63`) or non-canonical short lengths encoded in extended 16/64-bit forms, and enforce configurable `max_payload_len`.
     - Control frames (`0x8 Close`, `0x9 Ping`, `0xA Pong`) MUST have `FIN = 1` and `payload_len <= 125`; reject unknown opcodes (`0x3..0x7`, `0xB..0xF`).
2. **Fast SSE2 / Qword XOR Masking Engine (`ws_mask.asm`):**
   - High-speed in-place & out-of-place `ws_xor_mask(buf, len, mask_key32, phase_offset)`.
   - Handles arbitrary starting alignment, arbitrary `phase_offset` (`0..3`, rotating the 4-byte mask key cleanly across chunk boundaries!), SSE2 16-byte `pxor` bulk loop, qword 8-byte loop, and 0..15 byte scalar tail **without reading or writing past `buf + len`**.
3. **Fragmentation & Interleaved Control Frame State Machine (`ws_reasm.asm`):**
   - Streaming frame decoder (`ws_rx_feed`) that handles fragmented messages (`Text`/`Binary` with `FIN=0`, followed by `Continuation 0x0` frames until `FIN=1`).
   - RFC 6455 §5.4 requirement: **Control frames (`Ping`, `Pong`, `Close`) MAY be injected in the middle of a fragmented data message** and MUST be dispatched immediately without disturbing the active data reassembly buffer, payload offset, or UTF-8 incremental state!
   - Reject `Continuation` when no fragmented message is active, and reject new `Text`/`Binary` before previous fragmented message finishes.
4. **Streaming UTF-8 & Close Code Validator (`ws_utf8.asm`):**
   - Incremental DFA-based UTF-8 validator (handling multi-byte sequences split right across WebSocket fragment boundaries!).
   - Reject overlong encodings, UTF-16 surrogates (`U+D800..U+DFFF`), and codepoints `> U+10FFFF` (`AEGIS_ERR_UTF8` -> Close `1007`).
   - Validate Close frame payload: empty (0 bytes) OR `>= 2` bytes with valid RFC 6455 §7.4.1 status code (`1000..1003`, `1007..1011`, `3000..4999`; reject `1004, 1005, 1006, 1015`, 1-byte payload) + valid UTF-8 reason string.

## Structure & Target Size
- Define `ws_frame_hdr`, `ws_rx_state`, `ws_utf8_dfa`, and `ws_msg_event` in `target/src/ws_frame/ws_frame.inc` and `info.asm`.
- Include multi-fragment streaming tests, interleaved `Ping` mid-UTF-8-codepoint tests, unaligned SSE2 mask-tail canary tests (guard bytes immediately after buffer), 64-bit length MSB rejection, and RFC 6455 Autobahn-style edge cases in `target/tests/ws_frame/`.
- Aim for **~3,500–4,200 LOC in `src/ws_frame/`** and **~800–1,200 LOC in `tests/ws_frame/`**.
