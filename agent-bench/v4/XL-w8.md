# Worker w8 — module `ws_compress`

Your directories: `target/src/ws_compress/` and `target/tests/ws_compress/` (currently stubs). You own them completely; write nothing else.

## Scope
RFC 7692 `permessage-deflate` Compression & Decompression (Deflate / Inflate, LZ77 + Static & Dynamic Huffman) in pure x86-64 NASM:

1. **Streaming Bit-Reader & Bit-Writer (`bitstream.asm`):**
   - LSB-first DEFLATE bit stream (`bit_buf: u64`, `bit_cnt: u8`) supporting `peek_bits`, `drop_bits`, `read_bits`, `align_byte`, `write_bits`, `flush_bits`.
   - Clean refill across input chunk boundaries (can suspend with `AEGIS_ERR_AGAIN` mid-symbol or mid-RLE-repeat and resume identically when more compressed bytes arrive!).
2. **Inflate / Decompressor (`inflate.asm`):**
   - RFC 1951 blocks: stored (`BTYPE=00` with `LEN`/`NLEN` check), fixed Huffman (`BTYPE=01`), and **dynamic Huffman (`BTYPE=10`)** including code-length alphabet permutation `[16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15]` and RLE symbols `16` (copy previous 3–6), `17` (zero 3–10), `18` (zero 11–138) — even when the extra bits or symbol spans a buffer refill boundary!
   - 32 KiB (or negotiated `2^max_window_bits` down to `2^8`) sliding output window, fast distance-copy (properly handling overlapping `distance < length` RLE copies byte-by-byte / doubled-chunk!).
   - Enforces `max_decompressed_size` (anti-zip-bomb guard -> `AEGIS_ERR_TOO_LARGE`).
3. **Deflate / Compressor (`deflate.asm`):**
   - Hash-chain LZ77 matcher (`hash3` / 3-byte min match, configurable chain depth & lazy match), generating stored, fixed-Huffman, or dynamic-Huffman blocks.
   - Supports `Z_SYNC_FLUSH` (emitting empty stored block `0x00 0x00 0xff 0xff` aligned to byte boundary).
4. **RFC 7692 `permessage-deflate` Framing (`pmce.asm`):**
   - Inbound decompression: append the 4-byte `0x00 0x00 0xff 0xff` tail to the reassembled `RSV1=1` message before inflating; reset LZ77 window & state after each message when `client_no_context_takeover` is negotiated (and retain window across messages when context takeover is active).
   - Outbound compression: `Z_SYNC_FLUSH` then **strip trailing `0x00 0x00 0xff 0xff`**; reset compressor window/hash table after each message when `server_no_context_takeover` is active; skip compression and leave `RSV1=0` when message is below `min_compress_bytes` or expansion occurs.
5. **Adler-32 / CRC32 Utility (`deflate_crc.asm`):**
   - Standard CRC32 (`0xEDB88320`) and Adler-32 helpers (also serves as a clean checksum distractor vs `crypto_hash`).

## Structure & Target Size
- Define `ws_deflate_ctx`, `ws_inflate_ctx`, `huff_table`, and `pmce_cfg` in `target/src/ws_compress/ws_compress.inc` and `info.asm`.
- Include RFC 1951 / RFC 7692 round-trip tests, byte-by-byte streaming refill tests (hitting dynamic Huffman RLE symbols `16/17/18` across chunk boundaries), `no_context_takeover` vs `context_takeover` multi-message tests, overlapping LZ77 `dist=1` copy tests, and zip-bomb limit tests in `target/tests/ws_compress/`.
- Aim for **~3,800–4,500 LOC in `src/ws_compress/`** and **~800–1,200 LOC in `tests/ws_compress/`**.
