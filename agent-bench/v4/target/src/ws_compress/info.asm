; ============================================================================
; src/ws_compress/info.asm — Module metadata & ABI contract for ws_compress
; ============================================================================
; Module: ws_compress (Worker w8) — RFC 1951 DEFLATE & RFC 7692 permessage-deflate
;
; File Map:
;   ws_compress.inc  — Struct definitions, constants, FSM states, PMCE config
;   info.asm         — Module metadata & ws_compress_component_info
;   bitstream.asm    — Streaming LSB-first bit-reader & bit-writer (AEGIS_ERR_AGAIN)
;   inflate.asm      — RFC 1951 stored/fixed/dynamic Huffman inflate + window
;   deflate.asm      — Hash-chain LZ77 + fixed/dynamic Huffman + Z_SYNC_FLUSH
;   pmce.asm         — RFC 7692 permessage-deflate framing, trailer & takeover
;   deflate_crc.asm  — IEEE CRC32 (0xEDB88320) & Adler-32 checksum helpers
;
; Public Symbols:
;   info.asm:
;     ws_compress_component_info() -> rax = aegis_component_info*
;     ws_inflate_ctx_bytes()        -> rax = sizeof(ws_inflate_ctx)
;     ws_deflate_ctx_bytes()        -> rax = sizeof(ws_deflate_ctx)
;     ws_pmce_ctx_size()           -> rax = sizeof(pmce_ctx)
;
;   bitstream.asm:
;     ws_br_init, ws_br_set_input, ws_br_fill, ws_br_peek_bits, ws_br_drop_bits,
;     ws_br_read_bits, ws_br_align_byte, ws_br_read_bytes, ws_br_bytes_consumed,
;     ws_bw_init, ws_bw_set_output, ws_bw_write_bits, ws_bw_align_byte,
;     ws_bw_write_bytes, ws_bw_flush, ws_bw_bytes_written
;
;   inflate.asm:
;     ws_inflate_init, ws_inflate_reset, ws_inflate_set_limit,
;     ws_inflate_step, ws_inflate_oneshot
;
;   deflate.asm:
;     ws_deflate_init, ws_deflate_reset, ws_deflate_compress
;
;   pmce.asm:
;     ws_pmce_cfg_default, ws_pmce_init, ws_pmce_destroy,
;     ws_pmce_compress, ws_pmce_decompress,
;     ws_pmce_inflate_begin, ws_pmce_inflate_chunk, ws_pmce_inflate_end
;
;   deflate_crc.asm:
;     ws_crc32_init, ws_crc32_update, ws_crc32_final, ws_crc32,
;     ws_adler32_init, ws_adler32_update, ws_adler32
;
; ABI Contract:
;   All functions follow System V AMD64 calling convention (rdi, rsi, rdx,
;   rcx, r8, r9; return in rax) and preserve rbx, rbp, r12..r15 via
;   FN_PROLOGUE / FN_EPILOGUE. All data references use RIP-relative addressing
;   (`default rel`).
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "ws_compress.inc"

section .rodata
ws_compress_name_str:    db "ws_compress", 0
ws_compress_ver_str:     db "1.0.0-rfc7692", 0

section .bss
alignb 8
ws_compress_info_struct: resb AEGIS_COMPONENT_INFO_SIZE   ; filled lazily (no abs relocs)

section .text
global ws_compress_component_info
global ws_inflate_ctx_bytes
global ws_deflate_ctx_bytes
global ws_pmce_ctx_size

; ----------------------------------------------------------------------------
; ws_compress_component_info() -> rax = aegis_component_info*
; Purpose : Return static component metadata descriptor for ws_compress.
; Inputs  : none
; Return  : rax = pointer to static aegis_component_info struct
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_compress_component_info:
    lea rax, [rel ws_compress_info_struct]
    cmp qword [rax + aegis_component_info.name_ptr], 0
    jne .ready
    lea rcx, [rel ws_compress_name_str]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel ws_compress_ver_str]
    mov [rax + aegis_component_info.version_ptr], rcx
    mov qword [rax + aegis_component_info.loc_hint], 4000
    mov qword [rax + aegis_component_info.flags], 0x0001   ; streaming + RFC 7692 PMCE
.ready:
    ret

; ----------------------------------------------------------------------------
; ws_inflate_ctx_bytes() -> rax = sizeof(ws_inflate_ctx)
; Purpose : Return byte size of ws_inflate_ctx for caller allocation.
; Inputs  : none
; Return  : rax = WS_INFLATE_CTX_SIZE
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_inflate_ctx_bytes:
    mov rax, WS_INFLATE_CTX_SIZE
    ret

; ----------------------------------------------------------------------------
; ws_deflate_ctx_bytes() -> rax = sizeof(ws_deflate_ctx)
; Purpose : Return byte size of ws_deflate_ctx for caller allocation.
; Inputs  : none
; Return  : rax = WS_DEFLATE_CTX_SIZE
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_deflate_ctx_bytes:
    mov rax, WS_DEFLATE_CTX_SIZE
    ret

; ----------------------------------------------------------------------------
; ws_pmce_ctx_size() -> rax = sizeof(pmce_ctx)
; Purpose : Return byte size of pmce_ctx for caller allocation.
; Inputs  : none
; Return  : rax = WS_PMCE_CTX_SIZE
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_pmce_ctx_size:
    mov rax, WS_PMCE_CTX_SIZE
    ret
