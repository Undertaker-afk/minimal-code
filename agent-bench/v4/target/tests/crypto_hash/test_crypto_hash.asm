; ============================================================================
; tests/crypto_hash/test_crypto_hash.asm — Comprehensive crypto_hash test suite
; ============================================================================
; Module: crypto_hash (Worker w1)
; Covers:
;   - Module info, vtable dispatch, algorithm metadata, built-in self-test
;   - NIST FIPS 180-4 SHA-256 (empty, "abc", 56B boundary, 112B, streaming, clone)
;   - NIST FIPS 180-4 / RFC 3174 SHA-1 (empty, "abc", 56B boundary, streaming)
;   - RFC 4231 HMAC-SHA256 (TC1, TC2, TC6 131B key, streaming, verify)
;   - RFC 2202 HMAC-SHA1 (TC2)
;   - RFC 5869 HKDF-SHA256 (TC1, TC3 zero salt/info, >8160 rejection)
;   - RFC 8448 TLS 1.3 Key Schedule (Early Secret, Derive-Secret, traffic keys)
;   - Digest utilities (consttime eq, hex encode/decode, stack wipe, SSE2 xor)
;   - Dual-ABI callee-saved register canary verification
; ============================================================================
default rel

%include "test.inc"
%include "crypto_hash.inc"

DEFINE_OS_ENTRY aegis_main

section .rodata
; --- SHA-256 vectors (NIST FIPS 180-4) ---
v_abc: db "abc"
v_56b: db "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
v_112b: db "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno"
        db "ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"

exp_sha256_empty:
    db 0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14
    db 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24
    db 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c
    db 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55

exp_sha256_abc:
    db 0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea
    db 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23
    db 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c
    db 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad

exp_sha256_56b:
    db 0x24, 0x8d, 0x6a, 0x61, 0xd2, 0x06, 0x38, 0xb8
    db 0xe5, 0xc0, 0x26, 0x93, 0x0c, 0x3e, 0x60, 0x39
    db 0xa3, 0x3c, 0xe4, 0x59, 0x64, 0xff, 0x21, 0x67
    db 0xf6, 0xec, 0xed, 0xd4, 0x19, 0xdb, 0x06, 0xc1

exp_sha256_112b:
    db 0xcf, 0x5b, 0x16, 0xa7, 0x78, 0xaf, 0x83, 0x80
    db 0x03, 0x6c, 0xe5, 0x9e, 0x7b, 0x04, 0x92, 0x37
    db 0x0b, 0x24, 0x9b, 0x11, 0xe8, 0xf0, 0x7a, 0x51
    db 0xaf, 0xac, 0x45, 0x03, 0x7a, 0xfe, 0xe9, 0xd1

; --- SHA-1 vectors (FIPS 180-4 / RFC 3174) ---
exp_sha1_empty:
    db 0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d
    db 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90
    db 0xaf, 0xd8, 0x07, 0x09

exp_sha1_abc:
    db 0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a
    db 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c
    db 0x9c, 0xd0, 0xd8, 0x9d

exp_sha1_56b:
    db 0x84, 0x98, 0x3e, 0x44, 0x1c, 0x3b, 0xd2, 0x6e
    db 0xba, 0xae, 0x4a, 0xa1, 0xf9, 0x51, 0x29, 0xe5
    db 0xe5, 0x46, 0x70, 0xf1

; --- RFC 4231 HMAC-SHA256 vectors ---
hmac_tc1_key: times 20 db 0x0b
hmac_tc1_msg: db "Hi There"
exp_hmac_tc1:
    db 0xb0, 0x34, 0x4c, 0x61, 0xd8, 0xdb, 0x38, 0x53
    db 0x5c, 0xa8, 0xaf, 0xce, 0xaf, 0x0b, 0xf1, 0x2b
    db 0x88, 0x1d, 0xc2, 0x00, 0xc9, 0x83, 0x3d, 0xa7
    db 0x26, 0xe9, 0x37, 0x6c, 0x2e, 0x32, 0xcf, 0xf7

hmac_tc2_key: db "Jefe"
hmac_tc2_msg: db "what do ya want for nothing?"
exp_hmac_tc2:
    db 0x5b, 0xdc, 0xc1, 0x46, 0xbf, 0x60, 0x75, 0x4e
    db 0x6a, 0x04, 0x24, 0x26, 0x08, 0x95, 0x75, 0xc7
    db 0x5a, 0x00, 0x3f, 0x08, 0x9d, 0x27, 0x39, 0x83
    db 0x9d, 0xec, 0x58, 0xb9, 0x64, 0xec, 0x38, 0x43

exp_hmac_sha1_tc2:
    db 0xef, 0xfc, 0xdf, 0x6a, 0xe5, 0xeb, 0x2f, 0xa2
    db 0xd2, 0x74, 0x16, 0xd5, 0xf1, 0x84, 0xdf, 0x9c
    db 0x25, 0x9a, 0x7c, 0x79

hmac_tc6_key: times 131 db 0xaa
hmac_tc6_msg: db "Test Using Larger Than Block-Size Key - Hash Key First"
exp_hmac_tc6:
    db 0x60, 0xe4, 0x31, 0x59, 0x1e, 0xe0, 0xb6, 0x7f
    db 0x0d, 0x8a, 0x26, 0xaa, 0xcb, 0xf5, 0xb7, 0x7f
    db 0x8e, 0x0b, 0xc6, 0x21, 0x37, 0x28, 0xc5, 0x14
    db 0x05, 0x46, 0x04, 0x0f, 0x0e, 0xe3, 0x7f, 0x54

; --- RFC 5869 HKDF-SHA256 vectors ---
hkdf_tc1_ikm:  times 22 db 0x0b
hkdf_tc1_salt: db 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07
               db 0x08, 0x09, 0x0a, 0x0b, 0x0c
hkdf_tc1_info: db 0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7
               db 0xf8, 0xf9
exp_hkdf_tc1_prk:
    db 0x07, 0x77, 0x09, 0x36, 0x2c, 0x2e, 0x32, 0xdf
    db 0x0d, 0xdc, 0x3f, 0x0d, 0xc4, 0x7b, 0xba, 0x63
    db 0x90, 0xb6, 0xc7, 0x3b, 0xb5, 0x0f, 0x9c, 0x31
    db 0x22, 0xec, 0x84, 0x4a, 0xd7, 0xc2, 0xb3, 0xe5
exp_hkdf_tc1_okm:
    db 0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a
    db 0x90, 0x43, 0x4f, 0x64, 0xd0, 0x36, 0x2f, 0x2a
    db 0x2d, 0x2d, 0x0a, 0x90, 0xcf, 0x1a, 0x5a, 0x4c
    db 0x5d, 0xb0, 0x2d, 0x56, 0xec, 0xc4, 0xc5, 0xbf
    db 0x34, 0x00, 0x72, 0x08, 0xd5, 0xb8, 0x87, 0x18
    db 0x58, 0x65

exp_hkdf_tc3_prk:
    db 0x19, 0xef, 0x24, 0xa3, 0x2c, 0x71, 0x7b, 0x16
    db 0x7f, 0x33, 0xa9, 0x1d, 0x6f, 0x64, 0x8b, 0xdf
    db 0x96, 0x59, 0x67, 0x76, 0xaf, 0xdb, 0x63, 0x77
    db 0xac, 0x43, 0x4c, 0x1c, 0x29, 0x3c, 0xcb, 0x04
exp_hkdf_tc3_okm:
    db 0x8d, 0xa4, 0xe7, 0x75, 0xa5, 0x63, 0xc1, 0x8f
    db 0x71, 0x5f, 0x80, 0x2a, 0x06, 0x3c, 0x5a, 0x31
    db 0xb8, 0xa1, 0x1f, 0x5c, 0x5e, 0xe1, 0x87, 0x9e
    db 0xc3, 0x45, 0x4e, 0x5f, 0x3c, 0x73, 0x8d, 0x2d
    db 0x9d, 0x20, 0x13, 0x95, 0xfa, 0xa4, 0xb6, 0x1a
    db 0x96, 0xc8

; --- RFC 8448 §3 TLS 1.3 Key Schedule vectors ---
tls13_zeros32: times 32 db 0
tls13_lbl_derived: db "derived"
exp_tls13_early_secret:
    db 0x33, 0xad, 0x0a, 0x1c, 0x60, 0x7e, 0xc0, 0x3b
    db 0x09, 0xe6, 0xcd, 0x98, 0x93, 0x68, 0x0c, 0xe2
    db 0x10, 0xad, 0xf3, 0x00, 0xaa, 0x1f, 0x26, 0x60
    db 0xe1, 0xb2, 0x2e, 0x10, 0xf1, 0x70, 0xf9, 0x2a
exp_tls13_derived_empty:
    db 0x6f, 0x26, 0x15, 0xa1, 0x08, 0xc7, 0x02, 0xc5
    db 0x67, 0x8f, 0x54, 0xfc, 0x9d, 0xba, 0xb6, 0x97
    db 0x16, 0xc0, 0x76, 0x18, 0x9c, 0x48, 0x25, 0x0c
    db 0xeb, 0xea, 0xc3, 0x57, 0x6c, 0x36, 0x11, 0xba

; --- Hex test strings ---
hex_abc_lower: db "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", 0
hex_abc_upper: db "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD", 0
hex_bad_char:  db "ba78zzbf", 0

section .bss
    alignb 16
g_vt:        resb AEGIS_HASH_VTABLE_SIZE
g_ctx256:    resb SHA256_CTX_SIZE
g_ctx256_b:  resb SHA256_CTX_SIZE
g_ctx1:      resb SHA1_CTX_SIZE
g_ctx1_b:    resb SHA1_CTX_SIZE
g_hctx256:   resb HMAC_SHA256_CTX_SIZE
g_hctx1:     resb HMAC_SHA1_CTX_SIZE
g_out32:     resb 32
g_out32_b:   resb 32
g_out20:     resb 20
g_okm:       resb 64
g_hex:       resb 128
g_dec:       resb 64
g_buf120:    resb 128
g_slice:     resb AEGIS_SLICE_SIZE
g_abuf:      resb AEGIS_BUF_SIZE

section .text
global aegis_main

aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "crypto_hash"

    TEST_RUN "info_and_vtable", test_info_and_vtable
    TEST_RUN "sha256_nist_vectors", test_sha256_nist
    TEST_RUN "sha256_streaming_and_clone", test_sha256_streaming
    TEST_RUN "sha256_slice_and_buf", test_sha256_slice_buf
    TEST_RUN "sha1_nist_rfc3174", test_sha1_vectors
    TEST_RUN "sha1_streaming_and_clone", test_sha1_streaming
    TEST_RUN "hmac_sha256_rfc4231", test_hmac_sha256
    TEST_RUN "hmac_sha1_rfc2202", test_hmac_sha1
    TEST_RUN "hkdf_rfc5869", test_hkdf_rfc5869
    TEST_RUN "tls13_rfc8448_schedule", test_tls13_rfc8448
    TEST_RUN "digest_util_hex_xor_wipe", test_digest_util
    TEST_RUN "abi_callee_saved_canaries", test_abi_canaries

    TEST_SUITE_END
    FN_EPILOGUE 0

; ============================================================================
test_info_and_vtable:
    FN_PROLOGUE 0
    call crypto_hash_component_info
    ASSERT_NE rax, 0
    mov rbx, [rax + aegis_component_info.flags]
    ASSERT_EQ rbx, CRYPTO_HASH_CAP_ALL

    lea rdi, [rel g_vt]
    call crypto_hash_fill_vtable
    ASSERT_EQ rax, AEGIS_OK

    xor edi, edi
    call crypto_hash_fill_vtable
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    call crypto_hash_get_vtable
    ASSERT_NE rax, 0

    mov rdi, CRYPTO_HASH_ALG_SHA256
    call crypto_hash_algorithm_digest_size
    ASSERT_EQ rax, 32

    mov rdi, CRYPTO_HASH_ALG_SHA1
    call crypto_hash_algorithm_digest_size
    ASSERT_EQ rax, 20

    mov rdi, 99
    call crypto_hash_algorithm_digest_size
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED

    mov rdi, CRYPTO_HASH_ALG_HMAC_SHA256
    call crypto_hash_algorithm_block_size
    ASSERT_EQ rax, 64

    call crypto_hash_self_test
    ASSERT_EQ rax, AEGIS_OK
    FN_EPILOGUE 0

; ============================================================================
test_sha256_nist:
    FN_PROLOGUE 0
    ; 1. Empty string
    xor edi, edi
    xor esi, esi
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_empty]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; 2. "abc"
    lea rdi, [rel v_abc]
    mov rsi, 3
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_abc]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; 3. 56-byte boundary (two-block padding)
    lea rdi, [rel v_56b]
    mov rsi, 56
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_56b]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; 4. 112-byte two-block message
    lea rdi, [rel v_112b]
    mov rsi, 112
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_112b]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; 5. Error paths
    lea rdi, [rel v_abc]
    mov rsi, 3
    xor edx, edx
    call sha256_hash
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    xor edi, edi
    mov rsi, 3
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
test_sha256_streaming:
    FN_PROLOGUE 0
    ; Fill 120-byte pattern and compare one-shot vs multi-chunk streaming
    xor rcx, rcx
    lea rbx, [rel g_buf120]
.fill:
    mov al, cl
    xor al, 0x5A
    mov [rbx + rcx], al
    inc rcx
    cmp rcx, 120
    jb .fill

    lea rdi, [rel g_buf120]
    mov rsi, 120
    lea rdx, [rel g_out32]
    call sha256_hash
    ASSERT_EQ rax, AEGIS_OK

    ; Stream in chunks: 1 + 17 + 46 (=64) + 56 (=120), cloning at 64
    lea rdi, [rel g_ctx256]
    call sha256_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx256]
    lea rsi, [rel g_buf120]
    mov rdx, 1
    call sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx256]
    lea rsi, [rel g_buf120 + 1]
    mov rdx, 17
    call sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx256]
    lea rsi, [rel g_buf120 + 18]
    mov rdx, 46
    call sha256_update
    ASSERT_EQ rax, AEGIS_OK

    ; Clone mid-stream
    lea rdi, [rel g_ctx256_b]
    lea rsi, [rel g_ctx256]
    call sha256_clone
    ASSERT_EQ rax, AEGIS_OK

    ; Finish original with remaining 56 bytes
    lea rdi, [rel g_ctx256]
    lea rsi, [rel g_buf120 + 64]
    mov rdx, 56
    call sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx256]
    lea rsi, [rel g_out32_b]
    call sha256_final
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_out32]
    lea rsi, [rel g_out32_b]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Finish clone with remaining 56 bytes
    lea rdi, [rel g_ctx256_b]
    lea rsi, [rel g_buf120 + 64]
    mov rdx, 56
    call sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx256_b]
    lea rsi, [rel g_out32_b]
    call sha256_final
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_out32]
    lea rsi, [rel g_out32_b]
    ASSERT_MEM_EQ rdi, rsi, 32
    FN_EPILOGUE 0

; ============================================================================
test_sha256_slice_buf:
    FN_PROLOGUE 0
    lea rax, [rel v_abc]
    mov [rel g_slice + aegis_slice.ptr], rax
    mov qword [rel g_slice + aegis_slice.len], 3

    lea rdi, [rel g_slice]
    lea rsi, [rel g_out32]
    call sha256_hash_slice
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_abc]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rax, [rel v_56b]
    mov [rel g_abuf + aegis_buf.ptr], rax
    mov qword [rel g_abuf + aegis_buf.len], 56
    mov qword [rel g_abuf + aegis_buf.cap], 56
    mov qword [rel g_abuf + aegis_buf.flags], 0

    lea rdi, [rel g_abuf]
    lea rsi, [rel g_out32]
    call sha256_hash_buf
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_56b]
    ASSERT_MEM_EQ rdi, rsi, 32
    FN_EPILOGUE 0

; ============================================================================
test_sha1_vectors:
    FN_PROLOGUE 0
    xor edi, edi
    xor esi, esi
    lea rdx, [rel g_out20]
    call sha1_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out20]
    lea rsi, [rel exp_sha1_empty]
    ASSERT_MEM_EQ rdi, rsi, 20

    lea rdi, [rel v_abc]
    mov rsi, 3
    lea rdx, [rel g_out20]
    call sha1_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out20]
    lea rsi, [rel exp_sha1_abc]
    ASSERT_MEM_EQ rdi, rsi, 20

    lea rdi, [rel v_56b]
    mov rsi, 56
    lea rdx, [rel g_out20]
    call sha1_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out20]
    lea rsi, [rel exp_sha1_56b]
    ASSERT_MEM_EQ rdi, rsi, 20
    FN_EPILOGUE 0

; ============================================================================
test_sha1_streaming:
    FN_PROLOGUE 0
    lea rdi, [rel g_ctx1]
    call sha1_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx1]
    lea rsi, [rel v_56b]
    mov rdx, 29
    call sha1_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx1_b]
    lea rsi, [rel g_ctx1]
    call sha1_clone
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx1_b]
    lea rsi, [rel v_56b + 29]
    mov rdx, 27
    call sha1_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_ctx1_b]
    lea rsi, [rel g_out20]
    call sha1_final
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_out20]
    lea rsi, [rel exp_sha1_56b]
    ASSERT_MEM_EQ rdi, rsi, 20

    lea rdi, [rel g_ctx1]
    call sha1_zeroize
    ASSERT_EQ rax, AEGIS_OK
    FN_EPILOGUE 0

; ============================================================================
test_hmac_sha256:
    FN_PROLOGUE 0
    ; RFC 4231 TC1
    lea rdi, [rel hmac_tc1_key]
    mov rsi, 20
    lea rdx, [rel hmac_tc1_msg]
    mov rcx, 8
    lea r8, [rel g_out32]
    call hmac_sha256
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hmac_tc1]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; RFC 4231 TC2
    lea rdi, [rel hmac_tc2_key]
    mov rsi, 4
    lea rdx, [rel hmac_tc2_msg]
    mov rcx, 28
    lea r8, [rel g_out32]
    call hmac_sha256
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hmac_tc2]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; RFC 4231 TC6 (131-byte key > 64)
    lea rdi, [rel hmac_tc6_key]
    mov rsi, 131
    lea rdx, [rel hmac_tc6_msg]
    mov rcx, 54
    lea r8, [rel g_out32]
    call hmac_sha256
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hmac_tc6]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Streaming TC6 in 2 parts
    lea rdi, [rel g_hctx256]
    lea rsi, [rel hmac_tc6_key]
    mov rdx, 131
    call hmac_sha256_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_hctx256]
    lea rsi, [rel hmac_tc6_msg]
    mov rdx, 20
    call hmac_sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_hctx256]
    lea rsi, [rel hmac_tc6_msg + 20]
    mov rdx, 34
    call hmac_sha256_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_hctx256]
    lea rsi, [rel g_out32]
    call hmac_sha256_final
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hmac_tc6]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Constant-time verify (pass & fail)
    lea rdi, [rel hmac_tc2_key]
    mov rsi, 4
    lea rdx, [rel hmac_tc2_msg]
    mov rcx, 28
    lea r8, [rel exp_hmac_tc2]
    call hmac_sha256_verify
    ASSERT_EQ rax, 1

    lea rdi, [rel hmac_tc2_key]
    mov rsi, 4
    lea rdx, [rel hmac_tc2_msg]
    mov rcx, 28
    lea r8, [rel exp_hmac_tc1]
    call hmac_sha256_verify
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; ============================================================================
test_hmac_sha1:
    FN_PROLOGUE 0
    lea rdi, [rel hmac_tc2_key]
    mov rsi, 4
    lea rdx, [rel hmac_tc2_msg]
    mov rcx, 28
    lea r8, [rel g_out20]
    call hmac_sha1
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out20]
    lea rsi, [rel exp_hmac_sha1_tc2]
    ASSERT_MEM_EQ rdi, rsi, 20
    FN_EPILOGUE 0

; ============================================================================
test_hkdf_rfc5869:
    FN_PROLOGUE 0
    ; RFC 5869 Test Case 1
    lea rdi, [rel hkdf_tc1_salt]
    mov rsi, 13
    lea rdx, [rel hkdf_tc1_ikm]
    mov rcx, 22
    lea r8, [rel g_out32]
    call hkdf_extract
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hkdf_tc1_prk]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel g_out32]
    mov rsi, 32
    lea rdx, [rel hkdf_tc1_info]
    mov rcx, 10
    lea r8, [rel g_okm]
    mov r9, 42
    call hkdf_expand
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_okm]
    lea rsi, [rel exp_hkdf_tc1_okm]
    ASSERT_MEM_EQ rdi, rsi, 42

    ; RFC 5869 Test Case 3 (NULL salt, NULL info)
    xor edi, edi
    xor esi, esi
    lea rdx, [rel hkdf_tc1_ikm]
    mov rcx, 22
    lea r8, [rel g_out32]
    call hkdf_extract
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_hkdf_tc3_prk]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel g_out32]
    mov rsi, 32
    xor edx, edx
    xor ecx, ecx
    lea r8, [rel g_okm]
    mov r9, 42
    call hkdf_expand
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_okm]
    lea rsi, [rel exp_hkdf_tc3_okm]
    ASSERT_MEM_EQ rdi, rsi, 42

    ; Reject okm_len > 8160
    lea rdi, [rel g_out32]
    mov rsi, 32
    xor edx, edx
    xor ecx, ecx
    lea r8, [rel g_okm]
    mov r9, 8161
    call hkdf_expand
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
test_tls13_rfc8448:
    FN_PROLOGUE 0
    ; Early Secret = HKDF-Extract(0, 0)
    xor edi, edi
    xor esi, esi
    lea rdx, [rel tls13_zeros32]
    mov rcx, 32
    lea r8, [rel g_out32]
    call hkdf_extract
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_tls13_early_secret]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Derive-Secret(early_secret, "derived", SHA256(""))
    lea rdi, [rel g_out32]
    lea rsi, [rel tls13_lbl_derived]
    mov rdx, 7
    lea rcx, [rel exp_sha256_empty]
    lea r8, [rel g_out32_b]
    call tls13_derive_secret
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32_b]
    lea rsi, [rel exp_tls13_derived_empty]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Traffic key + IV + Finished + KeyUpdate smoke tests
    lea rdi, [rel g_out32_b]
    lea rsi, [rel g_okm]
    mov rdx, 16
    lea rcx, [rel g_out20]
    call tls13_derive_traffic_keys
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_out32_b]
    lea rsi, [rel g_out32]
    call tls13_finished_key
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel g_out32_b]
    lea rsi, [rel g_out32]
    call tls13_key_update_secret
    ASSERT_EQ rax, AEGIS_OK
    FN_EPILOGUE 0

; ============================================================================
test_digest_util:
    FN_PROLOGUE 0
    ; Hex encode exp_sha256_abc -> hex_abc_lower
    lea rdi, [rel exp_sha256_abc]
    mov rsi, 32
    lea rdx, [rel g_hex]
    mov rcx, 128
    call crypto_hex_encode
    ASSERT_EQ rax, 64
    lea rdi, [rel g_hex]
    lea rsi, [rel hex_abc_lower]
    ASSERT_MEM_EQ rdi, rsi, 65

    ; Hex decode uppercase -> exp_sha256_abc
    lea rdi, [rel hex_abc_upper]
    mov rsi, 64
    lea rdx, [rel g_dec]
    mov rcx, 64
    call crypto_hex_decode
    ASSERT_EQ rax, 32
    lea rdi, [rel g_dec]
    lea rsi, [rel exp_sha256_abc]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Constant-time eq on decoded digest
    lea rdi, [rel exp_sha256_abc]
    lea rsi, [rel g_dec]
    mov rdx, 32
    call crypto_digest_eq
    ASSERT_EQ rax, 1

    ; Invalid hex decode (odd length & bad char, verifies wipe of partial out)
    lea rdi, [rel hex_abc_lower]
    mov rsi, 3
    lea rdx, [rel g_dec]
    mov rcx, 64
    call crypto_hex_decode
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    lea rdi, [rel hex_bad_char]
    mov rsi, 8
    lea rdx, [rel g_dec]
    mov rcx, 64
    call crypto_hex_decode
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    movzx eax, byte [rel g_dec]
    ASSERT_EQ rax, 0

    ; XOR bytes (SSE2 32-byte self-xor == 0)
    lea rdi, [rel g_out32]
    lea rsi, [rel exp_sha256_abc]
    lea rdx, [rel exp_sha256_abc]
    mov rcx, 32
    call crypto_xor_bytes
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel g_out32]
    lea rsi, [rel tls13_zeros32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Stack wipe
    mov rdi, 256
    call crypto_wipe_stack
    ASSERT_EQ rax, AEGIS_OK
    FN_EPILOGUE 0

; ============================================================================
; test_abi_canaries — Verifies callee-saved registers & Win64 XMM6..15
; ============================================================================
test_abi_canaries:
    FN_PROLOGUE 160
    ; Save caller's XMM6..15 on stack before loading canaries
%if AEGIS_WIN64
    movdqu [rbp + 0],   xmm6
    movdqu [rbp + 16],  xmm7
    movdqu [rbp + 32],  xmm8
    movdqu [rbp + 48],  xmm9
    movdqu [rbp + 64],  xmm10
    movdqu [rbp + 80],  xmm11
    movdqu [rbp + 96],  xmm12
    movdqu [rbp + 112], xmm13
    movdqu [rbp + 128], xmm14
    movdqu [rbp + 144], xmm15
%endif

    mov rbx, 0x1111222233334444
    mov r12, 0x5555666677778888
    mov r13, 0x9999AAAABBBBCCCC
    mov r14, 0xDDDDEEEEFFFF0001
    mov r15, 0xCAFEBABEDEADBEEF
    mov rdi, 0x123456789ABCDEF0
    mov rsi, 0x0FEDCBA987654321

    mov rax, 0xA5A5A5A55A5A5A5A
    movq xmm6, rax
    movq xmm15, rax

    ; Call sha256_clone (uses SSE2 xmm0..xmm6)
    push rdi
    push rsi
    lea rdi, [rel g_ctx256_b]
    lea rsi, [rel g_ctx256]
    call sha256_clone
    pop rsi
    pop rdi

    ASSERT_EQ rbx, 0x1111222233334444
    ASSERT_EQ r12, 0x5555666677778888
    ASSERT_EQ r13, 0x9999AAAABBBBCCCC
    ASSERT_EQ r14, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r15, 0xCAFEBABEDEADBEEF
    ASSERT_EQ rdi, 0x123456789ABCDEF0
    ASSERT_EQ rsi, 0x0FEDCBA987654321

    movq rax, xmm6
    ASSERT_EQ rax, 0xA5A5A5A55A5A5A5A
    movq rax, xmm15
    ASSERT_EQ rax, 0xA5A5A5A55A5A5A5A

    ; Call hmac_sha256 (nested sha256_hash + SSE2 pad XOR)
    push rdi
    push rsi
    lea rdi, [rel hmac_tc6_key]
    mov rsi, 131
    lea rdx, [rel hmac_tc6_msg]
    mov rcx, 54
    lea r8, [rel g_out32]
    call hmac_sha256
    pop rsi
    pop rdi

    ASSERT_EQ rbx, 0x1111222233334444
    ASSERT_EQ r12, 0x5555666677778888
    ASSERT_EQ r13, 0x9999AAAABBBBCCCC
    ASSERT_EQ r14, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r15, 0xCAFEBABEDEADBEEF
    ASSERT_EQ rdi, 0x123456789ABCDEF0
    ASSERT_EQ rsi, 0x0FEDCBA987654321

%if AEGIS_WIN64
    movdqu xmm6,  [rbp + 0]
    movdqu xmm7,  [rbp + 16]
    movdqu xmm8,  [rbp + 32]
    movdqu xmm9,  [rbp + 48]
    movdqu xmm10, [rbp + 64]
    movdqu xmm11, [rbp + 80]
    movdqu xmm12, [rbp + 96]
    movdqu xmm13, [rbp + 112]
    movdqu xmm14, [rbp + 128]
    movdqu xmm15, [rbp + 144]
%endif
    FN_EPILOGUE 160
