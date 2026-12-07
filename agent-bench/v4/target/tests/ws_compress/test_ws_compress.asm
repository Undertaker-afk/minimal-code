; ============================================================================
; tests/ws_compress/test_ws_compress.asm — Pure-NASM Test Suite for ws_compress (w8)
; ============================================================================
; RFC 1951 inflate / RFC 7692 permessage-deflate tests.  Expected vectors were
; generated with Python zlib (raw deflate, wbits=-15; the sync-flush trailer
; is stripped for the PMCE vectors, exactly as a peer would send them).
;   1. Component metadata, context sizes, default config
;   2. CRC32 / Adler-32 known answers + streaming
;   3. Inflate: stored, fixed, dynamic (RLE 16/17/18 in the table header),
;      multi-block, dist=1 overlapping copy, 2^9 window, corrupt streams,
;      output overflow, zip-bomb limit
;   4. Streaming feeds (1-byte / small chunk) over the data path
;   5. Deflate -> inflate round trips (levels 0/1/4/6/9, up to 70000 bytes),
;      Z_SYNC_FLUSH trailer emission and stream continuation
;   6. RFC 7692: trailer append, context takeover vs no_context_takeover,
;      chunked inflate, compress/decompress session, min_compress / expansion
;   7. Callee-saved register (rbx, rbp, r12..r15) canaries
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"
%include "ws_compress.inc"

DEFINE_OS_ENTRY aegis_main

extern aegis_memcpy

extern ws_compress_component_info
extern ws_inflate_ctx_bytes
extern ws_deflate_ctx_bytes
extern ws_pmce_ctx_size

extern ws_crc32
extern ws_crc32_init
extern ws_crc32_update
extern ws_crc32_final
extern ws_adler32
extern ws_adler32_init
extern ws_adler32_update

extern ws_inflate_init
extern ws_inflate_reset
extern ws_inflate_set_limit
extern ws_inflate_step
extern ws_inflate_oneshot
extern ws_deflate_init
extern ws_deflate_compress

extern ws_pmce_cfg_default
extern ws_pmce_init
extern ws_pmce_compress
extern ws_pmce_decompress
extern ws_pmce_inflate_begin
extern ws_pmce_inflate_chunk
extern ws_pmce_inflate_end

%define OBUF_CAP    262144
%define CAP         262144

section .rodata
_alpha:     db "etaoin shrdlu", 10, "cmf"
_fox:       db "The quick brown fox jumps over the lazy dog. "
_fox_len    equ 45
_nine:      db "123456789"
_wiki:      db "Wikipedia"
_bad_btype: db 0x07
_bad_nlen:  db 0x01, 0x05, 0x00, 0x00, 0x00, "abcde"

_v_stored:
    db 0x01, 0x36, 0x00, 0xC9, 0xFF, 0x73, 0x74, 0x6F, 0x72, 0x65, 0x64, 0x20, 0x62, 0x6C, 0x6F, 0x63
    db 0x6B, 0x20, 0x70, 0x61, 0x79, 0x6C, 0x6F, 0x61, 0x64, 0x20, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35
    db 0x36, 0x37, 0x38, 0x39, 0x20, 0x2D, 0x2D, 0x20, 0x6E, 0x6F, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72
    db 0x65, 0x73, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x68, 0x65, 0x72, 0x65
_v_stored_len equ 59
_p_stored:
    db 0x73, 0x74, 0x6F, 0x72, 0x65, 0x64, 0x20, 0x62, 0x6C, 0x6F, 0x63, 0x6B, 0x20, 0x70, 0x61, 0x79
    db 0x6C, 0x6F, 0x61, 0x64, 0x20, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x20
    db 0x2D, 0x2D, 0x20, 0x6E, 0x6F, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F
    db 0x6E, 0x20, 0x68, 0x65, 0x72, 0x65
_p_stored_len equ 54
_v_fixed:
    db 0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0xC0, 0x20, 0xCB, 0xF3, 0x8B, 0x72, 0x52, 0x74, 0xA0
    db 0x9C, 0xC4, 0xF4, 0xC4, 0xCC, 0x3C, 0x45, 0x00
_v_fixed_len equ 24
_p_fixed:
    db 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x68, 0x65, 0x6C, 0x6C
    db 0x6F, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x6F, 0x72, 0x6C, 0x64, 0x2C, 0x20, 0x68
    db 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x61, 0x67, 0x61, 0x69, 0x6E, 0x21
_p_fixed_len equ 43
_v_dyn:
    db 0x15, 0x91, 0xB9, 0x11, 0x04, 0x31, 0x08, 0x04, 0x7D, 0xA2, 0x20, 0x15, 0x42, 0xE1, 0x13, 0x02
    db 0x14, 0x28, 0x4A, 0x49, 0xD6, 0xED, 0x55, 0x61, 0x61, 0xD0, 0x43, 0xCF, 0x5C, 0x49, 0xC0, 0x29
    db 0x3C, 0x01, 0x5E, 0x6E, 0x49, 0x5E, 0xA6, 0x8D, 0x64, 0xE7, 0x76, 0x10, 0x3E, 0x48, 0x21, 0xD6
    db 0x61, 0xEC, 0xDD, 0x1A, 0x7B, 0x3B, 0x3D, 0xD5, 0x06, 0xB4, 0xA2, 0x32, 0x6A, 0x0A, 0xAA, 0xA7
    db 0xD3, 0xBB, 0x56, 0x2C, 0x49, 0x54, 0x75, 0x17, 0xA5, 0x81, 0x84, 0x1D, 0x37, 0x1F, 0x1E, 0x6D
    db 0xC3, 0x8E, 0xCD, 0x69, 0xFB, 0xAC, 0xBE, 0x62, 0xBE, 0x85, 0x94, 0x2D, 0x6C, 0xF4, 0x98, 0x70
    db 0x2C, 0xC3, 0x10, 0xA6, 0x6B, 0xA9, 0x5B, 0xEB, 0xDC, 0x25, 0xF0, 0xC4, 0x26, 0xF2, 0xE0, 0x0A
    db 0x59, 0xAB, 0x21, 0xED, 0x2D, 0xC6, 0x0B, 0x75, 0x26, 0x9D, 0xF8, 0x69, 0x0B, 0xA5, 0x6F, 0x3C
    db 0x75, 0xBC, 0xE6, 0x2A, 0x47, 0xAF, 0xBD, 0xDF, 0x5C, 0xF9, 0x66, 0x3D, 0xCD, 0xF5, 0x00, 0x89
    db 0x05, 0xBB, 0x9E, 0xDC, 0x20, 0x75, 0x9E, 0xDB, 0x1C, 0xCC, 0xF0, 0x61, 0xA3, 0xF2, 0x43, 0x8E
    db 0x72, 0x3E, 0x4B, 0x87, 0x63, 0x9E, 0x2C, 0x12, 0x49, 0x7D, 0x04, 0xDF, 0x3D, 0xB4, 0x62, 0x8A
    db 0xDD, 0xB3, 0xFB, 0x0B, 0x2F, 0x92, 0xCB, 0x3F, 0xF0, 0xDF, 0x0B, 0x6E, 0xA9, 0x05, 0x5A, 0xD3
    db 0x75, 0xCD, 0x08, 0xB1, 0xBF, 0xDF, 0x0C, 0xAF, 0x54, 0xFB, 0x1A, 0xD5, 0xCF, 0x8F, 0x0C, 0xDB
    db 0x10, 0xD4, 0xC3, 0xB8, 0x7A, 0x76, 0xAE, 0x1B, 0xC7, 0x94, 0xE1, 0xC5, 0x87, 0xCC, 0x90, 0x70
    db 0x8B, 0x37, 0x87, 0xDC, 0xD0, 0xE7, 0x02, 0x36, 0x62, 0xD0, 0xE6, 0xEE, 0x16, 0xF0, 0xF4, 0xAF
    db 0x08, 0x55, 0x10, 0xDD, 0x2E, 0xC5, 0xAF, 0x97, 0xBF, 0x03, 0x03, 0xDF, 0x02, 0xF4, 0x46, 0xD1
    db 0xC5, 0xD9, 0xCC, 0xAB, 0x20, 0x5B, 0x31, 0xEB, 0xCE, 0xC8, 0xF2, 0x5D, 0x5F, 0x48, 0xBC, 0x8E
    db 0xEA, 0xE7, 0xCA, 0x9B, 0x4F, 0x1E, 0x3A, 0x8B, 0xB7, 0xD1, 0x89, 0x41, 0x93, 0xD7, 0x56, 0xDF
    db 0x65, 0x83, 0x90, 0x79, 0x27, 0xDE, 0x0F
_v_dyn_len equ 295
_p_dyn:
    db 0xC8, 0xC9, 0x62, 0x69, 0x0A, 0x20, 0xC8, 0x6A, 0x20, 0x6C, 0x67, 0x0A, 0x65, 0x6A, 0x65, 0x64
    db 0x69, 0x41, 0x65, 0x6A, 0x64, 0x63, 0x6B, 0x20, 0x41, 0x64, 0x6C, 0xC9, 0x6B, 0x67, 0x41, 0x20
    db 0xFA, 0x0A, 0x69, 0x62, 0x41, 0x61, 0x63, 0xC8, 0x61, 0x20, 0x6B, 0x68, 0x6B, 0x63, 0x67, 0x68
    db 0x68, 0x65, 0x41, 0xFA, 0x63, 0x63, 0x6B, 0x0A, 0x20, 0x64, 0x6A, 0x41, 0x6A, 0x64, 0x41, 0x6B
    db 0x41, 0x67, 0x41, 0x6A, 0xFA, 0x63, 0xC8, 0x6B, 0x68, 0x6A, 0x66, 0x67, 0x66, 0x62, 0x69, 0x20
    db 0x63, 0x63, 0x65, 0x65, 0x62, 0x63, 0x41, 0xC8, 0x0A, 0x69, 0x0A, 0x68, 0x67, 0xC9, 0x69, 0xFA
    db 0x20, 0x6C, 0x63, 0x6B, 0x64, 0x20, 0x6B, 0x67, 0x68, 0x61, 0x69, 0x64, 0x68, 0x6C, 0x66, 0x6B
    db 0xC9, 0x62, 0x64, 0x65, 0x68, 0x62, 0x41, 0x63, 0x61, 0x64, 0x67, 0x64, 0xC8, 0x63, 0x6C, 0x64
    db 0x62, 0x61, 0x67, 0x66, 0x64, 0x20, 0x67, 0x62, 0x61, 0x41, 0xC9, 0x64, 0x69, 0x63, 0x68, 0x63
    db 0x6A, 0x6C, 0xC9, 0x66, 0x62, 0x0A, 0xFA, 0x62, 0x64, 0xC8, 0x67, 0x69, 0x6C, 0x20, 0x66, 0x67
    db 0x62, 0x66, 0x66, 0x6B, 0x0A, 0x69, 0x64, 0xFA, 0x66, 0x61, 0x20, 0xC9, 0x0A, 0x6A, 0x6C, 0xC8
    db 0x69, 0x65, 0x41, 0x61, 0xFA, 0x63, 0x6B, 0x62, 0x41, 0x69, 0x65, 0x68, 0x20, 0x6C, 0x6A, 0x6C
    db 0x65, 0x6A, 0xC8, 0xC9, 0x63, 0x61, 0x67, 0x6B, 0x66, 0x68, 0x68, 0xFA, 0xC8, 0xC9, 0x62, 0xC8
    db 0xC9, 0x62, 0x66, 0xFA, 0x63, 0x69, 0x66, 0xFA, 0x0A, 0x20, 0x41, 0x61, 0x62, 0x20, 0x6B, 0x6A
    db 0xFA, 0x62, 0xC9, 0x67, 0x41, 0x63, 0x65, 0x61, 0xC8, 0xC9, 0x6B, 0x61, 0x67, 0x61, 0x61, 0x0A
    db 0x64, 0x67, 0x64, 0x67, 0x6A, 0x69, 0x66, 0x64, 0x20, 0xC8, 0x63, 0x61, 0x69, 0xFA, 0x64, 0x69
    db 0x65, 0x0A, 0x6C, 0x64, 0x65, 0x69, 0x61, 0x62, 0x62, 0x67, 0x69, 0x41, 0x6B, 0x6C, 0x62, 0x20
    db 0xFA, 0xC9, 0x6C, 0x41, 0x66, 0x67, 0xC8, 0x6A, 0x61, 0x65, 0x65, 0x69, 0x6B, 0x6B, 0x6C, 0x63
    db 0x6B, 0x62, 0x62, 0x69, 0x66, 0x65, 0x6A, 0x6C, 0xC8, 0x41, 0x65, 0x6A, 0x64, 0x20, 0x68, 0x62
    db 0x6A, 0x66, 0x0A, 0x63, 0x6A, 0xC8, 0x6B, 0x6A, 0xC9, 0x64, 0x64, 0x41, 0x20, 0x20, 0x6B, 0x6B
    db 0x64, 0x20, 0x64, 0x20, 0xC9, 0x62, 0x6A, 0x6B, 0x65, 0x66, 0xC8, 0x63, 0x63, 0x63, 0x67, 0x68
    db 0x62, 0xC8, 0x61, 0x64, 0xC8, 0x41, 0x0A, 0x6A, 0xFA, 0x20, 0x67, 0xC9, 0x63, 0x6C, 0x68, 0x69
    db 0x66, 0xC9, 0x67, 0x6C, 0x64, 0x63, 0x61, 0x0A, 0xFA, 0x67, 0x64, 0x20, 0xC8, 0x69, 0x67, 0x62
    db 0x67, 0x65, 0x64, 0x67, 0xFA, 0xC8, 0x6C, 0x41, 0x65, 0x64, 0x20, 0x65, 0xC8, 0xC9, 0x0A, 0x20
    db 0x6B, 0x20, 0x20, 0x67, 0x41, 0x68, 0x61, 0x6B, 0x6B, 0x6B, 0x62, 0x0A, 0x65, 0x69, 0x65, 0xC8
    db 0x6A, 0x20, 0x63, 0x63, 0x0A, 0x62, 0x63, 0x68, 0x65, 0x62, 0x6A, 0x61, 0xFA, 0x6B, 0x66, 0x65
    db 0xFA, 0x6C, 0x0A, 0xC8, 0x0A, 0x0A, 0x62, 0x63, 0x0A, 0x63, 0xC9, 0x67, 0x6A, 0x41, 0xC9, 0x20
    db 0xC8, 0x68, 0x61, 0x61, 0x66, 0x6A, 0x0A, 0x69, 0x6B, 0x63, 0x20, 0x69, 0x6A, 0xC9, 0xC8, 0xC8
    db 0x62, 0x66, 0x65, 0x68, 0x6A, 0x6B, 0x62, 0x62, 0x20, 0xC9, 0x65, 0x20, 0x63, 0x65, 0x6C, 0xC9
    db 0x62, 0xFA, 0xC8, 0xFA, 0x62, 0x64, 0x20, 0x65, 0x61, 0x62, 0x65, 0x6B, 0x64, 0x41, 0x6C, 0x67
    db 0xC8, 0x20, 0x64, 0x62, 0xFA, 0x6B, 0x64, 0x6A, 0x65, 0xC8, 0x6A, 0x64, 0x0A, 0x67, 0x62, 0xC8
    db 0xFA, 0x6C, 0x67, 0xFA
_p_dyn_len equ 500
V_DYN_HDR_BYTES equ 28
_v_dist1:
    db 0x4B, 0x4C, 0x1C, 0x05, 0xC4, 0x82, 0x28, 0x00
_v_dist1_len equ 8
_p_dist1:
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61
    db 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x61, 0x5A
_p_dist1_len equ 301
_v_multi:
    db 0x4A, 0xCB, 0x2C, 0x2A, 0x2E, 0x51, 0x28, 0x48, 0x2C, 0x2A, 0x51, 0xC8, 0x4F, 0x53, 0x28, 0xC9
    db 0x48, 0x55, 0x28, 0x2E, 0x29, 0x4A, 0x4D, 0xCC, 0xD5, 0x51, 0x48, 0xC3, 0x21, 0xA3, 0xA7, 0x00
    db 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x2B, 0x4E, 0x4D, 0xCE, 0xCF, 0x4B, 0x81, 0x48, 0xA5, 0xE5, 0xE7
    db 0xE4, 0xE4, 0x97, 0x17, 0x2B, 0x24, 0xA6, 0x95, 0xA4, 0x16, 0x41, 0x54, 0x55, 0xE6, 0x25, 0x2B
    db 0xA4, 0xE5, 0x94, 0x16, 0x67, 0x28, 0xE4, 0x26, 0x16, 0x65, 0xA7, 0x16, 0x59, 0xE3, 0x36, 0x0A
    db 0x00
_v_multi_len equ 81
_p_multi:
    db 0x66, 0x69, 0x72, 0x73, 0x74, 0x20, 0x70, 0x61, 0x72, 0x74, 0x20, 0x6F, 0x66, 0x20, 0x74, 0x68
    db 0x65, 0x20, 0x73, 0x74, 0x72, 0x65, 0x61, 0x6D, 0x2C, 0x20, 0x66, 0x69, 0x72, 0x73, 0x74, 0x20
    db 0x70, 0x61, 0x72, 0x74, 0x20, 0x6F, 0x66, 0x20, 0x74, 0x68, 0x65, 0x20, 0x73, 0x74, 0x72, 0x65
    db 0x61, 0x6D, 0x2E, 0x20, 0x73, 0x65, 0x63, 0x6F, 0x6E, 0x64, 0x20, 0x70, 0x61, 0x72, 0x74, 0x20
    db 0x66, 0x6F, 0x6C, 0x6C, 0x6F, 0x77, 0x73, 0x20, 0x61, 0x66, 0x74, 0x65, 0x72, 0x20, 0x74, 0x68
    db 0x65, 0x20, 0x73, 0x79, 0x6E, 0x63, 0x20, 0x66, 0x6C, 0x75, 0x73, 0x68, 0x20, 0x6D, 0x61, 0x72
    db 0x6B, 0x65, 0x72, 0x3B, 0x20, 0x66, 0x69, 0x72, 0x73, 0x74, 0x20, 0x70, 0x61, 0x72, 0x74, 0x20
    db 0x6F, 0x66, 0x20, 0x74, 0x68, 0x65, 0x20, 0x73, 0x74, 0x72, 0x65, 0x61, 0x6D, 0x2E
_p_multi_len equ 126
_v_win9:
    db 0x0B, 0xC9, 0x48, 0x55, 0x28, 0x2C, 0xCD, 0x4C, 0xCE, 0x56, 0x48, 0x2A, 0xCA, 0x2F, 0xCF, 0x53
    db 0x48, 0xCB, 0xAF, 0x50, 0xC8, 0x2A, 0xCD, 0x2D, 0x28, 0x56, 0xC8, 0x2F, 0x4B, 0x2D, 0x52, 0x28
    db 0x01, 0x4A, 0xE7, 0x24, 0x56, 0x55, 0x2A, 0xA4, 0xE4, 0xA7, 0xEB, 0x29, 0x84, 0x8C, 0x2A, 0x1E
    db 0x55, 0x3C, 0xAA, 0x78, 0x54, 0xF1, 0xA8, 0xE2, 0x51, 0xC5, 0xC3, 0x4B, 0x31, 0x00
_v_win9_len equ 62
_v_bomb:
    db 0xED, 0xC1, 0x31, 0x01, 0x00, 0x00, 0x00, 0xC2, 0xA0, 0xF5, 0x4F, 0x6D, 0x06, 0x7F, 0xA0, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
    db 0x80, 0xD7, 0x00
_v_bomb_len equ 211
_m1:
    db 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20
    db 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C
    db 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B
    db 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77
    db 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73
    db 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F
    db 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77
    db 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73
    db 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20
_m1_len equ 140
_m2:
    db 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20
    db 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C
    db 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B
    db 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77
    db 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77, 0x65, 0x62, 0x73
    db 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73, 0x73, 0x69, 0x6F
    db 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x20, 0x77
    db 0x65, 0x62, 0x73, 0x6F, 0x63, 0x6B, 0x65, 0x74, 0x20, 0x63, 0x6F, 0x6D, 0x70, 0x72, 0x65, 0x73
    db 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x77, 0x6F, 0x72, 0x6C, 0x64, 0x21, 0x20, 0x65, 0x78, 0x74, 0x72
    db 0x61
_m2_len equ 145
_t1:
    db 0xCA, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0x4F, 0x4D, 0x2A, 0xCE, 0x4F, 0xCE, 0x4E, 0x2D, 0x51
    db 0x48, 0xCE, 0xCF, 0x2D, 0x28, 0x4A, 0x2D, 0x2E, 0xCE, 0xCC, 0xCF, 0x53, 0x28, 0xCF, 0x2F, 0xCA
    db 0x49, 0x51, 0x54, 0xC8, 0xA0, 0x97, 0x12, 0x00, 0x00
_t1_len equ 41
_t2:
    db 0x1A, 0x4C, 0x4A, 0x52, 0x2B, 0x4A, 0x8A, 0x12, 0x01, 0x00
_t2_len equ 10
_t3:
    db 0x1A, 0x4C, 0x0E, 0x02, 0x00
_t3_len equ 5
_n1:
    db 0xCA, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0x4F, 0x4D, 0x2A, 0xCE, 0x4F, 0xCE, 0x4E, 0x2D, 0x51
    db 0x48, 0xCE, 0xCF, 0x2D, 0x28, 0x4A, 0x2D, 0x2E, 0xCE, 0xCC, 0xCF, 0x53, 0x28, 0xCF, 0x2F, 0xCA
    db 0x49, 0x51, 0x54, 0xC8, 0xA0, 0x97, 0x12, 0x00, 0x00
_n1_len equ 41
_n2:
    db 0xCA, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0x4F, 0x4D, 0x2A, 0xCE, 0x4F, 0xCE, 0x4E, 0x2D, 0x51
    db 0x48, 0xCE, 0xCF, 0x2D, 0x28, 0x4A, 0x2D, 0x2E, 0xCE, 0xCC, 0xCF, 0x53, 0x28, 0xCF, 0x2F, 0xCA
    db 0x49, 0x51, 0x54, 0xC8, 0xA0, 0x97, 0x92, 0xD4, 0x8A, 0x92, 0xA2, 0x44, 0x00, 0x00
_n2_len equ 46
_n3:
    db 0xCA, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0x4F, 0x4D, 0x2A, 0xCE, 0x4F, 0xCE, 0x4E, 0x2D, 0x51
    db 0x48, 0xCE, 0xCF, 0x2D, 0x28, 0x4A, 0x2D, 0x2E, 0xCE, 0xCC, 0xCF, 0x53, 0x28, 0xCF, 0x2F, 0xCA
    db 0x49, 0x51, 0x54, 0xC8, 0xA0, 0x97, 0x12, 0x00, 0x00
_n3_len equ 41


section .bss
    alignb 64
_inf_a:     resb WS_INFLATE_CTX_SIZE
    alignb 64
_inf_b:     resb WS_INFLATE_CTX_SIZE
    alignb 64
_def_a:     resb WS_DEFLATE_CTX_SIZE
    alignb 64
_def_b:     resb WS_DEFLATE_CTX_SIZE
    alignb 16
_pm_a:      resb WS_PMCE_CTX_SIZE
_pm_b:      resb WS_PMCE_CTX_SIZE
_cfg:       resb WS_PMCE_CFG_SIZE
_cfg_max:   resq 1
_obuf:      resb OBUF_CAP
_ibuf:      resb CAP
_cbuf:      resb CAP
_otot:      resq 1
_owr:       resq 1
_rsv1:      resd 2
_clen1:     resq 1
_save_rbp:  resq 1
_save_rax:  resq 1

; ----------------------------------------------------------------------------
; Callee-saved canaries
; ----------------------------------------------------------------------------
%macro CANARY_SET 0
    mov [rel _save_rbp], rbp
    mov rbx, 0x1111222233334444
    mov r12, 0x5555666677778888
    mov r13, 0x9999AAAABBBBCCCC
    mov r14, 0xDDDDEEEEFFFF0001
    mov r15, 0x123456789ABCDEF0
    mov rbp, 0x0F1E2D3C4B5A6978
%endmacro

%macro CANARY_CHECK 0
    mov [rel _save_rax], rax
    mov rax, 0x1111222233334444
    ASSERT_EQ rbx, rax
    mov rax, 0x5555666677778888
    ASSERT_EQ r12, rax
    mov rax, 0x9999AAAABBBBCCCC
    ASSERT_EQ r13, rax
    mov rax, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r14, rax
    mov rax, 0x123456789ABCDEF0
    ASSERT_EQ r15, rax
    mov rax, 0x0F1E2D3C4B5A6978
    ASSERT_EQ rbp, rax
    mov rbp, [rel _save_rbp]
    mov rax, [rel _save_rax]
%endmacro

; Expect _obuf[0.._otot) == label, _otot == len
%macro EXPECT_OUT 2
    mov rax, [rel _otot]
    ASSERT_EQ rax, %2
    lea rdi, [rel %1]
    lea rsi, [rel _obuf]
    ASSERT_MEM_EQ rsi, rdi, %2
%endmacro

; Decode vector (label, len, window_bits, first, chunk); result in rax / _otot
%macro INF_VEC 5
    lea rdi, [rel %1]
    mov esi, %2
    mov edx, %3
    mov ecx, %4
    mov r8d, %5
    call inflate_vec
%endmacro

; Server-role (is_server=1) / client-role pmce_setup shorthands
%macro PM_SETUP 6          ; pm, inf, def, is_server, client_nct, server_nct
    lea rdi, [rel %1]
    lea rsi, [rel %2]
    lea rdx, [rel %3]
    mov ecx, %4
    mov r8d, %5
    mov r9d, %6
    call pmce_setup
%endmacro

; Decode one pmce message; label, len
%macro PM_DEC 3            ; pm, vec, vec_len
    lea rdi, [rel %1]
    lea rsi, [rel %2]
    mov edx, %3
    call pmce_dec
%endmacro

%macro PM_DEC_CH 4         ; pm, vec, vec_len, chunk
    lea rdi, [rel %1]
    lea rsi, [rel %2]
    mov edx, %3
    mov ecx, %4
    call pmce_dec_chunked
%endmacro

section .text

; ----------------------------------------------------------------------------
; fill_text(rdi=buf, rsi=len, edx=seed): compressible LCG text (16-char alphabet)
; fill_rand(rdi=buf, rsi=len, edx=seed): incompressible LCG bytes
; ----------------------------------------------------------------------------
fill_text:
    mov eax, edx
    lea r8, [rel _alpha]
    xor ecx, ecx
.l: cmp rcx, rsi
    jae .d
    imul eax, eax, 1664525
    add eax, 1013904223
    mov r9d, eax
    shr r9d, 20
    and r9d, 15
    mov r9b, [r8 + r9]
    mov [rdi + rcx], r9b
    inc rcx
    jmp .l
.d: ret

fill_rand:
    mov eax, edx
    xor ecx, ecx
.l: cmp rcx, rsi
    jae .d
    imul eax, eax, 1664525
    add eax, 1013904223
    mov r9d, eax
    shr r9d, 24
    mov [rdi + rcx], r9b
    inc rcx
    jmp .l
.d: ret

; ----------------------------------------------------------------------------
; inflate_chunks(rdi=ctx, rsi=in, rdx=len, rcx=first_chunk, r8=chunk) -> rax=status
;   Feeds `first` bytes, then `chunk` bytes at a time (>=1) through
;   ws_inflate_step until it stops returning AGAIN. Output -> _obuf, _otot.
; ----------------------------------------------------------------------------
inflate_chunks:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov rbx, rcx
    mov r15, r8
    mov qword [rel _otot], 0
    mov rax, AEGIS_ERR_AGAIN
.loop:
    test r14, r14
    jz .done
    cmp rbx, r14
    cmova rbx, r14
    mov rdi, r12
    mov rsi, r13
    mov rdx, rbx
    lea rcx, [rel _obuf]
    add rcx, [rel _otot]
    mov r8, OBUF_CAP
    sub r8, [rel _otot]
    lea r9, [rbp + 0]
    call ws_inflate_step
    mov rcx, [rbp + 0]
    add [rel _otot], rcx
    add r13, rbx
    sub r14, rbx
    mov rbx, r15
    cmp rax, AEGIS_ERR_AGAIN
    je .loop
.done:
    FN_EPILOGUE 16

; inflate_vec(rdi=in, rsi=len, edx=window_bits, rcx=first, r8=chunk) -> rax
;   Fresh ctx (_inf_a) per call.
inflate_vec:
    FN_PROLOGUE 16
    mov [rbp + 0], rdi
    mov [rbp + 8], rsi
    mov r12, rcx
    mov r13, r8
    lea rdi, [rel _inf_a]
    mov esi, edx
    call ws_inflate_init
    lea rdi, [rel _inf_a]
    mov rsi, [rbp + 0]
    mov rdx, [rbp + 8]
    mov rcx, r12
    mov r8, r13
    call inflate_chunks
    FN_EPILOGUE 16

; ============================================================================
; Test 1: metadata, sizes, default config
; ============================================================================
test_info_and_sizes:
    FN_PROLOGUE 0
    call ws_compress_component_info
    ASSERT_NE rax, 0
    mov rdi, [rax]
    movzx eax, byte [rdi]
    ASSERT_EQ rax, 'w'
    call ws_inflate_ctx_bytes
    ASSERT_EQ rax, WS_INFLATE_CTX_SIZE
    call ws_deflate_ctx_bytes
    ASSERT_EQ rax, WS_DEFLATE_CTX_SIZE
    call ws_pmce_ctx_size
    ASSERT_EQ rax, WS_PMCE_CTX_SIZE
    ; declared struct layouts agree with the size constants
    mov rax, ws_inflate_ctx.window + WS_DEFLATE_WINDOW_SIZE
    ASSERT_EQ rax, WS_INFLATE_CTX_SIZE
    mov rax, ws_deflate_ctx.prev + 4 * WS_DEFLATE_WINDOW_SIZE
    ASSERT_EQ rax, WS_DEFLATE_CTX_SIZE
    lea rdi, [rel _cfg]
    call ws_pmce_cfg_default
    ASSERT_EQ rax, AEGIS_OK
    mov eax, [rel _cfg + pmce_cfg.client_max_window_bits]
    ASSERT_EQ rax, 15
    mov eax, [rel _cfg + pmce_cfg.min_compress_bytes]
    ASSERT_EQ rax, 64
    mov eax, [rel _cfg + pmce_cfg.client_no_context_takeover]
    ASSERT_EQ rax, 0
    mov rax, [rel _cfg + pmce_cfg.max_decompressed_size]
    ASSERT_EQ rax, WS_DEFAULT_MAX_DECOMP_SIZE
    xor edi, edi
    call ws_pmce_cfg_default
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; Test 2: CRC32 / Adler-32
; ============================================================================
test_crc_adler:
    FN_PROLOGUE 0
    lea rdi, [rel _nine]
    mov esi, 9
    call ws_crc32
    ASSERT_EQ rax, 0xCBF43926
    lea rdi, [rel _nine]
    xor esi, esi
    call ws_crc32
    ASSERT_EQ rax, 0
    call ws_crc32_init                  ; streaming 4 + 5
    mov rdi, rax
    lea rsi, [rel _nine]
    mov edx, 4
    call ws_crc32_update
    mov rdi, rax
    lea rsi, [rel _nine + 4]
    mov edx, 5
    call ws_crc32_update
    mov rdi, rax
    call ws_crc32_final
    ASSERT_EQ rax, 0xCBF43926
    lea rdi, [rel _wiki]
    mov esi, 9
    call ws_adler32
    ASSERT_EQ rax, 0x11E60398
    call ws_adler32_init
    ASSERT_EQ rax, 1
    mov rdi, rax
    lea rsi, [rel _wiki]
    mov edx, 3
    call ws_adler32_update
    mov rdi, rax
    lea rsi, [rel _wiki + 3]
    mov edx, 6
    call ws_adler32_update
    ASSERT_EQ rax, 0x11E60398
    ; 0xFF * 5552 (NMAX batch boundary): s1 = 1 + 255n, s2 = n + 255 n(n+1)/2
    lea rdi, [rel _ibuf]
    mov esi, 0xFF
    mov edx, 5553
    call aegis_memset_local
    lea rdi, [rel _ibuf]
    mov esi, 5553
    call ws_adler32
    mov rcx, rax
    shr rcx, 16
    and eax, 0xFFFF
    ; s1 = (1 + 255*5553) mod 65521 = 1415416 mod 65521 = 55696 ... verify via formula
    ASSERT_EQ rax, ((1 + 255 * 5553) % 65521)
    ASSERT_EQ rcx, ((5553 + 255 * 5553 * 5554 / 2) % 65521)
    FN_EPILOGUE 0

; aegis_memset_local(rdi=buf, esi=byte, edx=len)
aegis_memset_local:
    xor ecx, ecx
.l: cmp rcx, rdx
    jae .d
    mov [rdi + rcx], sil
    inc rcx
    jmp .l
.d: ret

; ============================================================================
; Test 3: stored block, whole + 1-byte trickle + truncation + overflow
; ============================================================================
test_inflate_stored:
    FN_PROLOGUE 0
    INF_VEC _v_stored, _v_stored_len, 15, _v_stored_len, _v_stored_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_stored, _p_stored_len
    INF_VEC _v_stored, _v_stored_len, 15, 1, 1      ; copy spans chunks
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_stored, _p_stored_len
    INF_VEC _v_stored, 10, 15, 10, 10               ; 5 header + 5 data, then AGAIN
    ASSERT_EQ rax, AEGIS_ERR_AGAIN
    mov rax, [rel _otot]
    ASSERT_EQ rax, 5
    lea rdi, [rel _inf_a]                           ; output buffer too small
    mov esi, 15
    call ws_inflate_init
    lea rdi, [rel _inf_a]
    lea rsi, [rel _v_stored]
    mov edx, _v_stored_len
    lea rcx, [rel _obuf]
    mov r8d, 10
    lea r9, [rel _owr]
    call ws_inflate_oneshot
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW
    mov rax, [rel _owr]
    ASSERT_EQ rax, 10
    FN_EPILOGUE 0

; ============================================================================
; Test 4: fixed Huffman, whole + chunked
; ============================================================================
test_inflate_fixed:
    FN_PROLOGUE 0
    INF_VEC _v_fixed, _v_fixed_len, 15, _v_fixed_len, _v_fixed_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_fixed, _p_fixed_len
    INF_VEC _v_fixed, _v_fixed_len, 15, 1, 1
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_fixed, _p_fixed_len
    INF_VEC _v_fixed, _v_fixed_len, 15, 3, 2
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_fixed, _p_fixed_len
    FN_EPILOGUE 0

; ============================================================================
; Test 5: dynamic Huffman (table header uses code-length symbols 16, 17, 18).
;   The header is fed whole; the symbol data after it is trickled so inflate
;   suspends mid Huffman symbol / mid length-distance pair.
; ============================================================================
test_inflate_dynamic:
    FN_PROLOGUE 0
    INF_VEC _v_dyn, _v_dyn_len, 15, _v_dyn_len, _v_dyn_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_dyn, _p_dyn_len
    INF_VEC _v_dyn, _v_dyn_len, 15, V_DYN_HDR_BYTES, 1
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_dyn, _p_dyn_len
    INF_VEC _v_dyn, _v_dyn_len, 15, V_DYN_HDR_BYTES, 5
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_dyn, _p_dyn_len
    lea rdi, [rel _inf_a]               ; oneshot API on a used context
    lea rsi, [rel _v_dyn]
    mov edx, _v_dyn_len
    lea rcx, [rel _obuf]
    mov r8d, OBUF_CAP
    lea r9, [rel _owr]
    call ws_inflate_oneshot
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _owr]
    mov [rel _otot], rax
    EXPECT_OUT _p_dyn, _p_dyn_len
    FN_EPILOGUE 0

; ============================================================================
; Test 6: overlapping distance=1 copy and a 2^9 window stream
; ============================================================================
test_inflate_overlap_and_window:
    FN_PROLOGUE 0
    INF_VEC _v_dist1, _v_dist1_len, 15, _v_dist1_len, _v_dist1_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_dist1, _p_dist1_len
    INF_VEC _v_dist1, _v_dist1_len, 15, 2, 1
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_dist1, _p_dist1_len
    xor ebx, ebx                        ; window 2^9: expected = fox x 40
.fill:
    lea rdi, [rel _ibuf]
    imul rax, rbx, _fox_len
    add rdi, rax
    lea rsi, [rel _fox]
    mov edx, _fox_len
    call aegis_memcpy
    inc ebx
    cmp ebx, 40
    jb .fill
    INF_VEC _v_win9, _v_win9_len, 9, _v_win9_len, _v_win9_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _ibuf, 1800
    INF_VEC _v_win9, _v_win9_len, 9, 100, 13
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _ibuf, 1800
    lea rdi, [rel _inf_a]               ; window bits out of range
    mov esi, 7
    call ws_inflate_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel _inf_a]
    mov esi, 16
    call ws_inflate_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; Test 7: multi-block stream with a Z_SYNC_FLUSH empty stored block mid-stream
; ============================================================================
test_inflate_multiblock:
    FN_PROLOGUE 0
    INF_VEC _v_multi, _v_multi_len, 15, _v_multi_len, _v_multi_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_multi, _p_multi_len
    INF_VEC _v_multi, _v_multi_len, 15, 11, 4
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_multi, _p_multi_len
    FN_EPILOGUE 0

; ============================================================================
; Test 8: corrupt streams / argument errors / reuse after reset
; ============================================================================
test_inflate_errors:
    FN_PROLOGUE 0
    INF_VEC _bad_btype, 1, 15, 1, 1
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    INF_VEC _bad_nlen, 10, 15, 10, 10
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    xor edi, edi
    xor esi, esi
    xor edx, edx
    xor ecx, ecx
    xor r8d, r8d
    xor r9d, r9d
    call ws_inflate_step
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel _inf_a]
    call ws_inflate_reset
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _inf_a]
    lea rsi, [rel _v_fixed]
    mov edx, _v_fixed_len
    mov ecx, _v_fixed_len
    mov r8d, _v_fixed_len
    call inflate_chunks
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _p_fixed, _p_fixed_len
    FN_EPILOGUE 0

; ============================================================================
; Test 9: anti zip-bomb limit
; ============================================================================
%macro BOMB_RUN 1
    lea rdi, [rel _inf_a]
    call ws_inflate_reset
    lea rdi, [rel _inf_a]
    mov esi, %1
    call ws_inflate_set_limit
    lea rdi, [rel _inf_a]
    lea rsi, [rel _v_bomb]
    mov edx, _v_bomb_len
    mov ecx, _v_bomb_len
    mov r8d, _v_bomb_len
    call inflate_chunks
%endmacro

test_inflate_zip_bomb:
    FN_PROLOGUE 0
    lea rdi, [rel _inf_a]
    mov esi, 15
    call ws_inflate_init
    BOMB_RUN 1000
    ASSERT_EQ rax, AEGIS_ERR_TOO_LARGE
    mov rax, [rel _otot]
    ASSERT_LT rax, 200000
    BOMB_RUN 200000                     ; exactly the decompressed size: allowed
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _otot]
    ASSERT_EQ rax, 200000
    BOMB_RUN 199999                     ; one byte short: rejected
    ASSERT_EQ rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 0

; ============================================================================
; deflate_rt(edi=level, rsi=size, edx=kind 0=text 1=random) -> rax=compressed len
;   Compresses _ibuf with WS_FINISH into _cbuf, inflates to _obuf, asserts equal.
; ============================================================================
deflate_rt:
    FN_PROLOGUE 0
    mov r12d, edi
    mov r13, rsi
    mov r14d, edx
    lea rdi, [rel _ibuf]
    mov rsi, r13
    mov edx, 77
    test r14d, r14d
    jnz .rnd
    call fill_text
    jmp .filled
.rnd:
    call fill_rand
.filled:
    lea rdi, [rel _def_a]
    mov esi, r12d
    mov edx, 15
    call ws_deflate_init
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _def_a]
    lea rsi, [rel _ibuf]
    mov rdx, r13
    lea rcx, [rel _cbuf]
    mov r8d, CAP
    mov r9d, WS_FINISH
    call ws_deflate_compress
    ASSERT_GE rax, 1
    mov rbx, rax
    lea rdi, [rel _cbuf]
    mov rsi, rbx
    mov edx, 15
    mov rcx, rbx
    mov r8, rbx
    call inflate_vec
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _otot]
    ASSERT_EQ rax, r13
    lea rsi, [rel _ibuf]
    lea rdi, [rel _obuf]
    ASSERT_MEM_EQ rdi, rsi, r13
    mov rax, rbx
    FN_EPILOGUE 0

%macro RT 3
    mov edi, %1
    mov esi, %2
    mov edx, %3
    call deflate_rt
%endmacro

; ============================================================================
; Test 10: deflate -> inflate round trips
; ============================================================================
test_deflate_roundtrip:
    FN_PROLOGUE 0
    RT 6, 1, 0
    RT 6, 100, 0
    RT 6, 3000, 0
    ASSERT_LT rax, 2400                 ; the text must actually compress
    RT 9, 5000, 0
    RT 1, 5000, 0
    RT 0, 3000, 0
    RT 6, 2000, 1                       ; incompressible data
    RT 6, 70000, 0                      ; crosses the 32 KiB window
    ASSERT_LT rax, 60000
    RT 4, 40000, 0
    RT 6, 0, 0                          ; empty message
    FN_EPILOGUE 0

; ============================================================================
; Test 11: Z_SYNC_FLUSH ends with 00 00 FF FF and the stream continues after it
; ============================================================================
test_deflate_sync_flush:
    FN_PROLOGUE 0
    lea rdi, [rel _ibuf]
    mov esi, 400
    mov edx, 9
    call fill_text
    lea rdi, [rel _def_a]
    mov esi, 6
    mov edx, 15
    call ws_deflate_init
    lea rdi, [rel _def_a]
    lea rsi, [rel _ibuf]
    mov edx, 400
    lea rcx, [rel _cbuf]
    mov r8d, CAP
    mov r9d, WS_SYNC_FLUSH
    call ws_deflate_compress
    ASSERT_GE rax, 5
    mov rbx, rax
    lea rcx, [rel _cbuf]
    mov eax, [rcx + rbx - 4]
    ASSERT_EQ rax, 0xFFFF0000
    lea rdi, [rel _def_a]               ; same text again -> back-references
    lea rsi, [rel _ibuf]
    mov edx, 400
    lea rcx, [rel _cbuf]
    add rcx, rbx
    mov r8d, CAP - 4096
    mov r9d, WS_FINISH
    call ws_deflate_compress
    ASSERT_GE rax, 1
    ASSERT_LT rax, 100
    add rbx, rax
    lea rdi, [rel _cbuf]
    mov rsi, rbx
    mov edx, 15
    mov rcx, rbx
    mov r8, rbx
    call inflate_vec
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _otot]
    ASSERT_EQ rax, 800
    lea rsi, [rel _ibuf]
    lea rdi, [rel _obuf]
    ASSERT_MEM_EQ rdi, rsi, 400
    lea rsi, [rel _ibuf]
    lea rdi, [rel _obuf + 400]
    ASSERT_MEM_EQ rdi, rsi, 400
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; pmce_setup(rdi=pm, rsi=inf, rdx=def, ecx=is_server, r8d=client_nct, r9d=server_nct)
;   Uses _cfg_max (0 = default max_decompressed_size).
; ----------------------------------------------------------------------------
pmce_setup:
    FN_PROLOGUE 16
    mov [rbp + 0], r9
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov ebx, ecx
    mov r15d, r8d
    lea rdi, [rel _cfg]
    call ws_pmce_cfg_default
    mov [rel _cfg + pmce_cfg.is_server], ebx
    mov [rel _cfg + pmce_cfg.client_no_context_takeover], r15d
    mov rax, [rbp + 0]
    mov [rel _cfg + pmce_cfg.server_no_context_takeover], eax
    mov rax, [rel _cfg_max]
    test rax, rax
    jz .nomax
    mov [rel _cfg + pmce_cfg.max_decompressed_size], rax
.nomax:
    mov rdi, r12
    lea rsi, [rel _cfg]
    mov rdx, r13
    mov rcx, r14
    call ws_pmce_init
    FN_EPILOGUE 16

; pmce_dec(rdi=pm, rsi=in, rdx=len) -> rax ; output _obuf, length _otot
pmce_dec:
    FN_PROLOGUE 0
    lea rcx, [rel _obuf]
    mov r8d, OBUF_CAP
    lea r9, [rel _owr]
    call ws_pmce_decompress
    mov rcx, [rel _owr]
    mov [rel _otot], rcx
    FN_EPILOGUE 0

; pmce_dec_chunked(rdi=pm, rsi=in, rdx=len, rcx=chunk) -> rax ; output _obuf, _otot
pmce_dec_chunked:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov qword [rel _otot], 0
    call ws_pmce_inflate_begin
    test rax, rax
    jnz .out
.loop:
    test r14, r14
    jz .end
    mov rbx, r15
    cmp rbx, r14
    cmova rbx, r14
    mov rdi, r12
    mov rsi, r13
    mov rdx, rbx
    lea rcx, [rel _obuf]
    add rcx, [rel _otot]
    mov r8d, OBUF_CAP
    sub r8, [rel _otot]
    lea r9, [rbp + 0]
    call ws_pmce_inflate_chunk
    mov rcx, [rbp + 0]
    add [rel _otot], rcx
    add r13, rbx
    sub r14, rbx
    cmp rax, AEGIS_ERR_AGAIN
    je .loop
    test rax, rax
    jnz .out
    jmp .loop
.end:
    mov rdi, r12
    lea rsi, [rel _obuf]
    add rsi, [rel _otot]
    mov edx, OBUF_CAP
    sub rdx, [rel _otot]
    lea rcx, [rbp + 0]
    call ws_pmce_inflate_end
    mov rcx, [rbp + 0]
    add [rel _otot], rcx
.out:
    FN_EPILOGUE 16

; ============================================================================
; Test 12: RFC 7692 trailer + context takeover across 3 messages
; ============================================================================
test_pmce_context_takeover:
    FN_PROLOGUE 0
    mov qword [rel _cfg_max], 0
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 0, 0
    ASSERT_EQ rax, AEGIS_OK
    PM_DEC _pm_a, _t1, _t1_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_DEC _pm_a, _t2, _t2_len         ; decodes only if message 1's window is kept
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m2, _m2_len
    PM_DEC _pm_a, _t3, _t3_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 0, 0     ; fresh ctx, chunked feed
    ASSERT_EQ rax, AEGIS_OK
    PM_DEC_CH _pm_a, _t1, _t1_len, 5
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_DEC_CH _pm_a, _t2, _t2_len, 3
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m2, _m2_len
    PM_DEC_CH _pm_a, _t3, _t3_len, 1
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    FN_EPILOGUE 0

; ============================================================================
; Test 13: no_context_takeover — each message is an independent stream
; ============================================================================
test_pmce_no_context_takeover:
    FN_PROLOGUE 0
    mov qword [rel _cfg_max], 0
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 1, 0     ; server: inbound = client_nct
    ASSERT_EQ rax, AEGIS_OK
    PM_DEC _pm_a, _n1, _n1_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_DEC _pm_a, _n2, _n2_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m2, _m2_len
    PM_DEC _pm_a, _n3, _n3_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_SETUP _pm_b, _inf_b, _def_b, 0, 0, 1     ; client: inbound = server_nct
    ASSERT_EQ rax, AEGIS_OK
    PM_DEC_CH _pm_b, _n2, _n2_len, 4
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m2, _m2_len
    PM_DEC_CH _pm_b, _n1, _n1_len, 1
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    PM_DEC _pm_b, _n3, _n3_len
    ASSERT_EQ rax, AEGIS_OK
    EXPECT_OUT _m1, _m1_len
    FN_EPILOGUE 0

; ============================================================================
; Test 14: pmce anti zip-bomb limit
; ============================================================================
test_pmce_limit:
    FN_PROLOGUE 0
    mov qword [rel _cfg_max], 100
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 0, 0
    ASSERT_EQ rax, AEGIS_OK
    PM_DEC _pm_a, _t1, _t1_len          ; m1 is 140 bytes > 100
    ASSERT_EQ rax, AEGIS_ERR_TOO_LARGE
    mov qword [rel _cfg_max], 0
    FN_EPILOGUE 0

; pmce_cmp(rdi=pm, rsi=in, rdx=len) -> rax = out len; _rsv1 set; output _cbuf
pmce_cmp:
    FN_PROLOGUE 0
    lea rcx, [rel _cbuf]
    mov r8d, CAP
    lea r9, [rel _rsv1]
    call ws_pmce_compress
    FN_EPILOGUE 0

; pm_cmp_dec(rdi=in, rsi=len) -> rax = compressed len.
;   Server (_pm_a) compresses (RSV1 must be 1, trailer stripped); client (_pm_b)
;   decompresses; result must equal the input.
pm_cmp_dec:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    lea rdi, [rel _pm_a]
    mov rsi, r12
    mov rdx, r13
    call pmce_cmp
    ASSERT_GE rax, 1
    mov rbx, rax
    mov eax, [rel _rsv1]
    ASSERT_EQ rax, 1
    lea rcx, [rel _cbuf]
    mov eax, [rcx + rbx - 4]
    cmp eax, 0xFFFF0000                 ; the sync-flush trailer must be gone
    setne al
    movzx eax, al
    ASSERT_EQ rax, 1
    lea rdi, [rel _pm_b]
    lea rsi, [rel _cbuf]
    mov rdx, rbx
    call pmce_dec
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _otot]
    ASSERT_EQ rax, r13
    lea rdi, [rel _obuf]
    mov rsi, r12
    ASSERT_MEM_EQ rdi, rsi, r13
    mov rax, rbx
    FN_EPILOGUE 0

; ============================================================================
; Test 15: pmce compress -> decompress session (server -> client), takeover on
; ============================================================================
test_pmce_compress_session:
    FN_PROLOGUE 0
    mov qword [rel _cfg_max], 0
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 0, 0     ; server: compresses
    ASSERT_EQ rax, AEGIS_OK
    PM_SETUP _pm_b, _inf_b, _def_b, 0, 0, 0     ; client: decompresses
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _ibuf]
    mov esi, 1500
    mov edx, 31
    call fill_text
    lea rdi, [rel _ibuf]                ; message 1
    mov esi, 1500
    call pm_cmp_dec
    ASSERT_LT rax, 1500
    mov [rel _clen1], rax
    lea rdi, [rel _ibuf]                ; message 2: identical, takeover => tiny
    mov esi, 1500
    call pm_cmp_dec
    mov rcx, [rel _clen1]
    ASSERT_LT rax, rcx
    lea rdi, [rel _pm_a]                ; message 3: < min_compress_bytes -> raw
    lea rsi, [rel _ibuf]
    mov edx, 10
    call pmce_cmp
    ASSERT_EQ rax, 10
    mov eax, [rel _rsv1]
    ASSERT_EQ rax, 0
    lea rsi, [rel _ibuf]
    lea rdi, [rel _cbuf]
    ASSERT_MEM_EQ rdi, rsi, 10
    lea rdi, [rel _ibuf + 4096]         ; message 4: incompressible -> RSV1 = 0
    mov esi, 200
    mov edx, 99
    call fill_rand
    lea rdi, [rel _pm_a]
    lea rsi, [rel _ibuf + 4096]
    mov edx, 200
    call pmce_cmp
    ASSERT_EQ rax, 200
    mov eax, [rel _rsv1]
    ASSERT_EQ rax, 0
    lea rsi, [rel _ibuf + 4096]
    lea rdi, [rel _cbuf]
    ASSERT_MEM_EQ rdi, rsi, 200
    lea rdi, [rel _ibuf]                ; message 5: compressible again
    mov esi, 1500
    call pm_cmp_dec
    lea rdi, [rel _pm_a]                ; output buffer too small
    lea rsi, [rel _ibuf]
    mov edx, 1500
    lea rcx, [rel _cbuf]
    mov r8d, 8
    lea r9, [rel _rsv1]
    call ws_pmce_compress
    ASSERT_LT rax, 0
    FN_EPILOGUE 0

; ============================================================================
; Test 16: callee-saved registers preserved across the public entry points
; ============================================================================
test_abi_callee_saved_regs:
    FN_PROLOGUE 0
    CANARY_SET
    lea rdi, [rel _nine]
    mov esi, 9
    call ws_crc32
    CANARY_CHECK
    ASSERT_EQ rax, 0xCBF43926
    CANARY_SET
    lea rdi, [rel _wiki]
    mov esi, 9
    call ws_adler32
    CANARY_CHECK
    ASSERT_EQ rax, 0x11E60398
    lea rdi, [rel _inf_a]
    mov esi, 15
    call ws_inflate_init
    CANARY_SET
    lea rdi, [rel _inf_a]
    lea rsi, [rel _v_dyn]
    mov edx, _v_dyn_len
    lea rcx, [rel _obuf]
    mov r8d, OBUF_CAP
    lea r9, [rel _owr]
    call ws_inflate_oneshot
    CANARY_CHECK
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _def_a]
    mov esi, 6
    mov edx, 15
    call ws_deflate_init
    lea rdi, [rel _ibuf]
    mov esi, 700
    mov edx, 5
    call fill_text
    CANARY_SET
    lea rdi, [rel _def_a]
    lea rsi, [rel _ibuf]
    mov edx, 700
    lea rcx, [rel _cbuf]
    mov r8d, CAP
    mov r9d, WS_SYNC_FLUSH
    call ws_deflate_compress
    CANARY_CHECK
    ASSERT_GE rax, 5
    mov qword [rel _cfg_max], 0
    PM_SETUP _pm_a, _inf_a, _def_a, 1, 0, 0
    PM_SETUP _pm_b, _inf_b, _def_b, 0, 0, 0
    CANARY_SET
    lea rdi, [rel _pm_a]
    lea rsi, [rel _ibuf]
    mov edx, 700
    lea rcx, [rel _cbuf]
    mov r8d, CAP
    lea r9, [rel _rsv1]
    call ws_pmce_compress
    CANARY_CHECK
    ASSERT_GE rax, 1
    mov rdx, rax
    CANARY_SET
    lea rdi, [rel _pm_b]
    lea rsi, [rel _cbuf]
    lea rcx, [rel _obuf]
    mov r8d, OBUF_CAP
    lea r9, [rel _owr]
    call ws_pmce_decompress
    CANARY_CHECK
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _owr]
    ASSERT_EQ rax, 700
    FN_EPILOGUE 0

; ============================================================================
global aegis_main
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "ws_compress (RFC 1951 inflate/deflate, RFC 7692 permessage-deflate)"

    TEST_RUN "info_and_sizes",                test_info_and_sizes
    TEST_RUN "crc32_adler32",                 test_crc_adler
    TEST_RUN "inflate_stored",                test_inflate_stored
    TEST_RUN "inflate_fixed_huffman",         test_inflate_fixed
    TEST_RUN "inflate_dynamic_huffman",       test_inflate_dynamic
    TEST_RUN "inflate_overlap_and_window",    test_inflate_overlap_and_window
    TEST_RUN "inflate_multiblock_sync",       test_inflate_multiblock
    TEST_RUN "inflate_corrupt_streams",       test_inflate_errors
    TEST_RUN "inflate_zip_bomb_limit",        test_inflate_zip_bomb
    TEST_RUN "deflate_inflate_roundtrip",     test_deflate_roundtrip
    TEST_RUN "deflate_sync_flush_trailer",    test_deflate_sync_flush
    TEST_RUN "pmce_context_takeover",         test_pmce_context_takeover
    TEST_RUN "pmce_no_context_takeover",      test_pmce_no_context_takeover
    TEST_RUN "pmce_decompress_limit",         test_pmce_limit
    TEST_RUN "pmce_compress_session",         test_pmce_compress_session
    TEST_RUN "abi_callee_saved_regs",         test_abi_callee_saved_regs

    TEST_SUITE_END
    FN_EPILOGUE 0
