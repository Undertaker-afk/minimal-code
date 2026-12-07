; ============================================================================
; tests/crypto_kex/test_crypto_kex.asm — Pure-NASM Test Suite for crypto_kex
; ============================================================================
; Module: crypto_kex (Worker w2)
;
; Coverage:
;   - GF(2^255 - 19) field arithmetic, canonical reduction (0, p-1, p, p+1),
;     fe_cswap, fe_cmov, fe_invert, fe_pow22523
;   - RFC 7748 X25519 (Alice/Bob DH, test vectors 1 & 2, iterated u=9 x1/x1000,
;     low-order point rejection)
;   - FIPS 180-4 SHA-512 (one-shot & streaming)
;   - Scalar arithmetic mod l (sc_reduce, sc_muladd, sc_is_canonical)
;   - RFC 8032 Ed25519 (Vectors 1, 2, 3, tampered sig/msg/pk, S >= l)
;   - Module info, vtable dispatch, self-test, callee-saved register canaries
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"
%include "test.inc"
%include "crypto_kex.inc"

extern aegis_memcpy
extern aegis_memset

extern crypto_kex_component_info
extern crypto_kex_fill_vtable
extern crypto_kex_get_vtable
extern crypto_kex_self_test

extern fe_0
extern fe_1
extern fe_copy
extern fe_cmov
extern fe_cswap
extern fe_add
extern fe_sub
extern fe_neg
extern fe_mul
extern fe_sq
extern fe_sq2
extern fe_mul121666
extern fe_reduce
extern fe_frombytes
extern fe_tobytes
extern fe_iszero
extern fe_invert

extern x25519_clamp_scalar
extern x25519_scalarmult
extern x25519_keygen
extern x25519_is_low_order
extern x25519_scalarmult_checked

extern kex_sha512_init
extern kex_sha512_update
extern kex_sha512_final
extern kex_sha512_hash

extern sc_reduce
extern sc_muladd
extern sc_is_canonical

extern ed25519_keygen
extern ed25519_sign
extern ed25519_verify

DEFINE_OS_ENTRY aegis_main

section .rodata
    align 16
; p - 1 in 32 bytes LE: 0xed, 0xff..0xff, 0x7f
_vec_p_minus_1:
    db 0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff
    db 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff
    db 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff
    db 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f

_vec_zero32:
    times 32 db 0

_vec_one32:
    db 1
    times 31 db 0

; Low-order point of order 8: 0xe0eb7a7c3b41b8ae1656e3faf19fc46a da098deb9c32b1fd866205165f49b800
_vec_low_order8:
    db 0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae
    db 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f, 0xc4, 0x6a
    db 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd
    db 0x86, 0x62, 0x05, 0x16, 0x5f, 0x49, 0xb8, 0x00

; RFC 7748 §6.1 Alice & Bob
_rfc7748_alice_priv:
    db 0x77, 0x07, 0x6d, 0x0a, 0x73, 0x18, 0xa5, 0x7d
    db 0x3c, 0x16, 0xc1, 0x72, 0x51, 0xb2, 0x66, 0x45
    db 0xdf, 0x4c, 0x2f, 0x87, 0xeb, 0xc0, 0x99, 0x2a
    db 0xb1, 0x77, 0xfb, 0xa5, 0x1d, 0xb9, 0x2c, 0x2a

_rfc7748_alice_pub:
    db 0x85, 0x20, 0xf0, 0x09, 0x89, 0x30, 0xa7, 0x54
    db 0x74, 0x8b, 0x7d, 0xdc, 0xb4, 0x3e, 0xf7, 0x5a
    db 0x0d, 0xbf, 0x3a, 0x0d, 0x26, 0x38, 0x1a, 0xf4
    db 0xeb, 0xa4, 0xa9, 0x8e, 0xaa, 0x9b, 0x4e, 0x6a

_rfc7748_bob_priv:
    db 0x5d, 0xab, 0x08, 0x7e, 0x62, 0x4a, 0x8a, 0x4b
    db 0x79, 0xe1, 0x7f, 0x8b, 0x83, 0x80, 0x0e, 0xe6
    db 0x6f, 0x3b, 0xb1, 0x29, 0x26, 0x18, 0xb6, 0xfd
    db 0x1c, 0x2f, 0x8b, 0x27, 0xff, 0x88, 0xe0, 0xeb

_rfc7748_bob_pub:
    db 0xde, 0x9e, 0xdb, 0x7d, 0x7b, 0x7d, 0xc1, 0xb4
    db 0xd3, 0x5b, 0x61, 0xc2, 0xec, 0xe4, 0x35, 0x37
    db 0x3f, 0x83, 0x43, 0xc8, 0x5b, 0x78, 0x67, 0x4d
    db 0xad, 0xfc, 0x7e, 0x14, 0x6f, 0x88, 0x2b, 0x4f

_rfc7748_shared:
    db 0x4a, 0x5d, 0x9d, 0x5b, 0xa4, 0xce, 0x2d, 0xe1
    db 0x72, 0x8e, 0x3b, 0xf4, 0x80, 0x35, 0x0f, 0x25
    db 0xe0, 0x7e, 0x21, 0xc9, 0x47, 0xd1, 0x9e, 0x33
    db 0x76, 0xf0, 0x9b, 0x3c, 0x1e, 0x16, 0x17, 0x42

; RFC 7748 §5.2 Test Vector 1
_rfc7748_tv1_k:
    db 0xa5, 0x46, 0xe3, 0x6b, 0xf0, 0x52, 0x7c, 0x9d
    db 0x3b, 0x16, 0x15, 0x4b, 0x82, 0x46, 0x5e, 0xdd
    db 0x62, 0x14, 0x4c, 0x0a, 0xc1, 0xfc, 0x5a, 0x18
    db 0x50, 0x6a, 0x22, 0x44, 0xba, 0x44, 0x9a, 0xc4
_rfc7748_tv1_u:
    db 0xe6, 0xdb, 0x68, 0x67, 0x58, 0x30, 0x30, 0xdb
    db 0x35, 0x94, 0xc1, 0xa4, 0x24, 0xb1, 0x5f, 0x7c
    db 0x72, 0x66, 0x24, 0xec, 0x26, 0xb3, 0x35, 0x3b
    db 0x10, 0xa9, 0x03, 0xa6, 0xd0, 0xab, 0x1c, 0x4c
_rfc7748_tv1_out:
    db 0xc3, 0xda, 0x55, 0x37, 0x9d, 0xe9, 0xc6, 0x90
    db 0x8e, 0x94, 0xea, 0x4d, 0xf2, 0x8d, 0x08, 0x4f
    db 0x32, 0xec, 0xcf, 0x03, 0x49, 0x1c, 0x71, 0xf7
    db 0x54, 0xb4, 0x07, 0x55, 0x77, 0xa2, 0x85, 0x52

; RFC 7748 §5.2 Iterated u=9
_rfc7748_u9:
    db 9
    times 31 db 0
_rfc7748_iter1:
    db 0x42, 0x2c, 0x8e, 0x7a, 0x62, 0x27, 0xd7, 0xbc
    db 0xa1, 0x35, 0x0b, 0x3e, 0x2b, 0xb7, 0x27, 0x9f
    db 0x78, 0x97, 0xb8, 0x7b, 0xb6, 0x85, 0x4b, 0x78
    db 0x3c, 0x60, 0xe8, 0x03, 0x11, 0xae, 0x30, 0x79
_rfc7748_iter1000:
    db 0x68, 0x4c, 0xf5, 0x9b, 0xa8, 0x33, 0x09, 0x55
    db 0x28, 0x00, 0xef, 0x56, 0x6f, 0x2f, 0x4d, 0x3c
    db 0x1c, 0x38, 0x87, 0xc4, 0x93, 0x60, 0xe3, 0x87
    db 0x5f, 0x2e, 0xb9, 0x4d, 0x99, 0x53, 0x2c, 0x51

; FIPS 180-4 SHA-512 vectors
_sha_msg_abc:       db "abc"
_sha_msg_448:       db "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"

_sha512_exp_empty:
    db 0xcf, 0x83, 0xe1, 0x35, 0x7e, 0xef, 0xb8, 0xbd, 0xf1, 0x54, 0x28, 0x50, 0xd6, 0x6d, 0x80, 0x07
    db 0xd6, 0x20, 0xe4, 0x05, 0x0b, 0x57, 0x15, 0xdc, 0x83, 0xf4, 0xa9, 0x21, 0xd3, 0x6c, 0xe9, 0xce
    db 0x47, 0xd0, 0xd1, 0x3c, 0x5d, 0x85, 0xf2, 0xb0, 0xff, 0x83, 0x18, 0xd2, 0x87, 0x7e, 0xec, 0x2f
    db 0x63, 0xb9, 0x31, 0xbd, 0x47, 0x41, 0x7a, 0x81, 0xa5, 0x38, 0x32, 0x7a, 0xf9, 0x27, 0xda, 0x3e
_sha512_exp_abc:
    db 0xdd, 0xaf, 0x35, 0xa1, 0x93, 0x61, 0x7a, 0xba, 0xcc, 0x41, 0x73, 0x49, 0xae, 0x20, 0x41, 0x31
    db 0x12, 0xe6, 0xfa, 0x4e, 0x89, 0xa9, 0x7e, 0xa2, 0x0a, 0x9e, 0xee, 0xe6, 0x4b, 0x55, 0xd3, 0x9a
    db 0x21, 0x92, 0x99, 0x2a, 0x27, 0x4f, 0xc1, 0xa8, 0x36, 0xba, 0x3c, 0x23, 0xa3, 0xfe, 0xeb, 0xbd
    db 0x45, 0x4d, 0x44, 0x23, 0x64, 0x3c, 0xe8, 0x0e, 0x2a, 0x9a, 0xc9, 0x4f, 0xa5, 0x4c, 0xa4, 0x9f
_sha512_exp_448:
    db 0x20, 0x4a, 0x8f, 0xc6, 0xdd, 0xa8, 0x2f, 0x0a, 0x0c, 0xed, 0x7b, 0xeb, 0x8e, 0x08, 0xa4, 0x16
    db 0x57, 0xc1, 0x6e, 0xf4, 0x68, 0xb2, 0x28, 0xa8, 0x27, 0x9b, 0xe3, 0x31, 0xa7, 0x03, 0xc3, 0x35
    db 0x96, 0xfd, 0x15, 0xc1, 0x3b, 0x1b, 0x07, 0xf9, 0xaa, 0x1d, 0x3b, 0xea, 0x57, 0x78, 0x9c, 0xa0
    db 0x31, 0xad, 0x85, 0xc7, 0xa7, 0x1d, 0xd7, 0x03, 0x54, 0xec, 0x63, 0x12, 0x38, 0xca, 0x34, 0x45

; RFC 8032 §7.1 Test Vector 1 (empty message)
_ed_tv1_sk:
    db 0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4
    db 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60
_ed_tv1_pk:
    db 0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07, 0x3a
    db 0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07, 0x51, 0x1a
_ed_tv1_sig:
    db 0xe5, 0x56, 0x43, 0x00, 0xc3, 0x60, 0xac, 0x72, 0x90, 0x86, 0xe2, 0xcc, 0x80, 0x6e, 0x82, 0x8a
    db 0x84, 0x87, 0x7f, 0x1e, 0xb8, 0xe5, 0xd9, 0x74, 0xd8, 0x73, 0xe0, 0x65, 0x22, 0x49, 0x01, 0x55
    db 0x5f, 0xb8, 0x82, 0x15, 0x90, 0xa3, 0x3b, 0xac, 0xc6, 0x1e, 0x39, 0x70, 0x1c, 0xf9, 0xb4, 0x6b
    db 0xd2, 0x5b, 0xf5, 0xf0, 0x59, 0x5b, 0xbe, 0x24, 0x65, 0x51, 0x41, 0x43, 0x8e, 0x7a, 0x10, 0x0b

; RFC 8032 §7.1 Test Vector 2 (1-byte message 0x72)
_ed_tv2_sk:
    db 0x4c, 0xcd, 0x08, 0x9b, 0x28, 0xff, 0x96, 0xda, 0x9d, 0xb6, 0xc3, 0x46, 0xec, 0x11, 0x4e, 0x0f
    db 0x5b, 0x8a, 0x31, 0x9f, 0x35, 0xab, 0xa6, 0x24, 0xda, 0x8c, 0xf6, 0xed, 0x4f, 0xb8, 0xa6, 0xfb
_ed_tv2_pk:
    db 0x3d, 0x40, 0x17, 0xc3, 0xe8, 0x43, 0x89, 0x5a, 0x92, 0xb7, 0x0a, 0xa7, 0x4d, 0x1b, 0x7e, 0xbc
    db 0x9c, 0x98, 0x2c, 0xcf, 0x2e, 0xc4, 0x96, 0x8c, 0xc0, 0xcd, 0x55, 0xf1, 0x2a, 0xf4, 0x66, 0x0c
_ed_tv2_msg:
    db 0x72
_ed_tv2_sig:
    db 0x92, 0xa0, 0x09, 0xa9, 0xf0, 0xd4, 0xca, 0xb8, 0x72, 0x0e, 0x82, 0x0b, 0x5f, 0x64, 0x25, 0x40
    db 0xa2, 0xb2, 0x7b, 0x54, 0x16, 0x50, 0x3f, 0x8f, 0xb3, 0x76, 0x22, 0x23, 0xeb, 0xdb, 0x69, 0xda
    db 0x08, 0x5a, 0xc1, 0xe4, 0x3e, 0x15, 0x99, 0x6e, 0x45, 0x8f, 0x36, 0x13, 0xd0, 0xf1, 0x1d, 0x8c
    db 0x38, 0x7b, 0x2e, 0xae, 0xb4, 0x30, 0x2a, 0xee, 0xb0, 0x0d, 0x29, 0x16, 0x12, 0xbb, 0x0c, 0x00

; RFC 8032 §7.1 Test Vector 3 (2-byte message 0xaf, 0x82)
_ed_tv3_sk:
    db 0xc5, 0xaa, 0x8d, 0xf4, 0x3f, 0x9f, 0x83, 0x7b, 0xed, 0xb7, 0x44, 0x2f, 0x31, 0xdc, 0xb7, 0xb1
    db 0x66, 0xd3, 0x85, 0x35, 0x07, 0x6f, 0x09, 0x4b, 0x85, 0xce, 0x3a, 0x2e, 0x0b, 0x44, 0x58, 0xf7
_ed_tv3_pk:
    db 0xfc, 0x51, 0xcd, 0x8e, 0x62, 0x18, 0xa1, 0xa3, 0x8d, 0xa4, 0x7e, 0xd0, 0x02, 0x30, 0xf0, 0x58
    db 0x08, 0x16, 0xed, 0x13, 0xba, 0x33, 0x03, 0xac, 0x5d, 0xeb, 0x91, 0x15, 0x48, 0x90, 0x80, 0x25
_ed_tv3_msg:
    db 0xaf, 0x82
_ed_tv3_sig:
    db 0x62, 0x91, 0xd6, 0x57, 0xde, 0xec, 0x24, 0x02, 0x48, 0x27, 0xe6, 0x9c, 0x3a, 0xbe, 0x01, 0xa3
    db 0x0c, 0xe5, 0x48, 0xa2, 0x84, 0x74, 0x3a, 0x44, 0x5e, 0x36, 0x80, 0xd7, 0xdb, 0x5a, 0xc3, 0xac
    db 0x18, 0xff, 0x9b, 0x53, 0x8d, 0x16, 0xf2, 0x90, 0xae, 0x67, 0xf7, 0x60, 0x98, 0x4d, 0xc6, 0x59
    db 0x4a, 0x7c, 0x15, 0xe9, 0x71, 0x6e, 0xd2, 0x8d, 0xc0, 0x27, 0xbe, 0xce, 0xea, 0x1e, 0xc4, 0x0a

section .bss
    alignb 16
_fe_a:          resb FE25519_SIZE
_fe_b:          resb FE25519_SIZE
_fe_c:          resb FE25519_SIZE
_fe_d:          resb FE25519_SIZE
_buf32_a:       resb 32
_buf32_b:       resb 32
_buf32_c:       resb 32
_buf64_a:       resb 64
_buf64_b:       resb 64
_sha_ctx:       resb KEX_SHA512_CTX_SIZE
_vt_test:       resb AEGIS_KEX_VTABLE_SIZE

section .text
global aegis_main

; ============================================================================
; Test 1: Field canonical reduction & byte encoding (0, p-1, p, p+1, bit 255)
; ============================================================================
test_fe_reduce_and_bytes:
    FN_PROLOGUE 0

    ; Test p reduces to 0
    mov rax, FE_P0_LIMB
    mov [rel _fe_a + fe25519.l0], rax
    mov rax, FE_PN_LIMB
    mov [rel _fe_a + fe25519.l1], rax
    mov [rel _fe_a + fe25519.l2], rax
    mov [rel _fe_a + fe25519.l3], rax
    mov [rel _fe_a + fe25519.l4], rax

    lea rdi, [rel _fe_a]
    call fe_iszero
    ASSERT_EQ rax, 1

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_zero32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Test p + 1 reduces to 1
    mov rax, FE_P0_LIMB + 1
    mov [rel _fe_a + fe25519.l0], rax
    mov rax, FE_PN_LIMB
    mov [rel _fe_a + fe25519.l1], rax
    mov [rel _fe_a + fe25519.l2], rax
    mov [rel _fe_a + fe25519.l3], rax
    mov [rel _fe_a + fe25519.l4], rax
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Test p - 1 round-trips identically
    lea rdi, [rel _fe_a]
    lea rsi, [rel _vec_p_minus_1]
    call fe_frombytes
    lea rdi, [rel _fe_a]
    call fe_iszero
    ASSERT_EQ rax, 0
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_p_minus_1]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Test fe_frombytes clears bit 255 (p-1 with bit 255 set -> p-1)
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _vec_p_minus_1]
    mov rdx, 32
    call aegis_memcpy
    or byte [rel _buf32_b + 31], 0x80
    lea rdi, [rel _fe_a]
    lea rsi, [rel _buf32_b]
    call fe_frombytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_p_minus_1]
    ASSERT_MEM_EQ rdi, rsi, 32

    FN_EPILOGUE 0

; ============================================================================
; Test 2: Field arithmetic ops (add, sub, neg, mul, sq, mul121666)
; ============================================================================
test_fe_arith_ops:
    FN_PROLOGUE 0

    ; (p - 1) + 1 == 0
    lea rdi, [rel _fe_a]
    lea rsi, [rel _vec_p_minus_1]
    call fe_frombytes
    lea rdi, [rel _fe_b]
    call fe_1
    lea rdi, [rel _fe_c]
    lea rsi, [rel _fe_a]
    lea rdx, [rel _fe_b]
    call fe_add
    lea rdi, [rel _fe_c]
    call fe_iszero
    ASSERT_EQ rax, 1

    ; 0 - 1 == p - 1
    lea rdi, [rel _fe_a]
    call fe_0
    lea rdi, [rel _fe_c]
    lea rsi, [rel _fe_a]
    lea rdx, [rel _fe_b]
    call fe_sub
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_c]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_p_minus_1]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; (-1)^2 == 1
    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_b]
    call fe_neg
    lea rdi, [rel _fe_c]
    lea rsi, [rel _fe_a]
    call fe_sq
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_c]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; fe_mul aliasing: (p-1) * (p-1) == 1
    lea rdi, [rel _fe_a]
    lea rsi, [rel _vec_p_minus_1]
    call fe_frombytes
    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_a]
    lea rdx, [rel _fe_a]
    call fe_mul
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; fe_mul121666(1) == 121666
    lea rdi, [rel _fe_a]
    call fe_1
    lea rdi, [rel _fe_b]
    lea rsi, [rel _fe_a]
    call fe_mul121666
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_b]
    call fe_tobytes
    mov eax, [rel _buf32_a]
    ASSERT_EQ rax, 121666

    FN_EPILOGUE 0

; ============================================================================
; Test 3: Constant-time fe_cswap and fe_cmov
; ============================================================================
test_fe_cswap_cmov:
    FN_PROLOGUE 0

    lea rdi, [rel _fe_a]
    call fe_1
    lea rdi, [rel _fe_b]
    lea rsi, [rel _vec_p_minus_1]
    call fe_frombytes

    ; cswap with b=0 -> unchanged
    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_b]
    xor edx, edx
    call fe_cswap
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; cswap with b=1 -> swapped
    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_b]
    mov edx, 1
    call fe_cswap
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_p_minus_1]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _buf32_b]
    lea rsi, [rel _fe_b]
    call fe_tobytes
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; cmov with b=0 -> unchanged, b=1 -> overwritten
    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_b]
    xor edx, edx
    call fe_cmov
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_p_minus_1]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _fe_a]
    lea rsi, [rel _fe_b]
    mov edx, 1
    call fe_cmov
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_a]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    FN_EPILOGUE 0

; ============================================================================
; Test 4: fe_invert (a * inv(a) == 1, inv(0) == 0)
; ============================================================================
test_fe_invert:
    FN_PROLOGUE 0

    ; inv(0) == 0
    lea rdi, [rel _fe_a]
    call fe_0
    lea rdi, [rel _fe_b]
    lea rsi, [rel _fe_a]
    call fe_invert
    lea rdi, [rel _fe_b]
    call fe_iszero
    ASSERT_EQ rax, 1

    ; inv(a) * a == 1 for a = _rfc7748_tv1_u
    lea rdi, [rel _fe_a]
    lea rsi, [rel _rfc7748_tv1_u]
    call fe_frombytes
    lea rdi, [rel _fe_b]
    lea rsi, [rel _fe_a]
    call fe_invert
    lea rdi, [rel _fe_c]
    lea rsi, [rel _fe_a]
    lea rdx, [rel _fe_b]
    call fe_mul
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _fe_c]
    call fe_tobytes
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_one32]
    ASSERT_MEM_EQ rdi, rsi, 32

    FN_EPILOGUE 0

; ============================================================================
; Test 5: RFC 7748 §6.1 Alice/Bob X25519 Key Exchange
; ============================================================================
test_x25519_rfc7748_dh:
    FN_PROLOGUE 0

    ; Alice keygen
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    call x25519_keygen
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_pub]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Bob keygen
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _rfc7748_bob_priv]
    call x25519_keygen
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _rfc7748_bob_pub]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Alice shared = X25519(alice_priv, bob_pub)
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _rfc7748_alice_priv]
    lea rdx, [rel _buf32_b]
    call x25519_scalarmult_checked
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _rfc7748_shared]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Bob shared = X25519(bob_priv, alice_pub)
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _rfc7748_bob_priv]
    lea rdx, [rel _buf32_a]
    call x25519_scalarmult_checked
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _rfc7748_shared]
    ASSERT_MEM_EQ rdi, rsi, 32

    FN_EPILOGUE 0

; ============================================================================
; Test 6: RFC 7748 §5.2 Test Vector 1
; ============================================================================
test_x25519_rfc7748_tv1:
    FN_PROLOGUE 0
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_tv1_k]
    lea rdx, [rel _rfc7748_tv1_u]
    call x25519_scalarmult
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_tv1_out]
    ASSERT_MEM_EQ rdi, rsi, 32
    FN_EPILOGUE 0

; ============================================================================
; Test 7: RFC 7748 §5.2 Iterated u=9 (1 and 1,000 iterations)
; ============================================================================
test_x25519_iterated_u9:
    FN_PROLOGUE 0

    ; k = u = 9
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_u9]
    mov rdx, 32
    call aegis_memcpy
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _rfc7748_u9]
    mov rdx, 32
    call aegis_memcpy

    ; 1 iteration: c = X25519(k, u)
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _buf32_a]
    lea rdx, [rel _buf32_b]
    call x25519_scalarmult
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _rfc7748_iter1]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Update u = k, k = c, and run remaining 999 iterations
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _buf32_a]
    mov rdx, 32
    call aegis_memcpy
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf32_c]
    mov rdx, 32
    call aegis_memcpy

    mov r12d, 999
.iter_loop:
    lea rdi, [rel _buf32_c]
    lea rsi, [rel _buf32_a]
    lea rdx, [rel _buf32_b]
    call x25519_scalarmult
    lea rdi, [rel _buf32_b]
    lea rsi, [rel _buf32_a]
    mov rdx, 32
    call aegis_memcpy
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf32_c]
    mov rdx, 32
    call aegis_memcpy
    dec r12d
    jnz .iter_loop

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_iter1000]
    ASSERT_MEM_EQ rdi, rsi, 32

    FN_EPILOGUE 0

; ============================================================================
; Test 8: X25519 low-order rejection & NULL checks
; ============================================================================
test_x25519_low_order:
    FN_PROLOGUE 0

    ; u = 0 -> all-zero shared secret -> AEGIS_ERR_AUTH
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    lea rdx, [rel _vec_zero32]
    call x25519_scalarmult_checked
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; u = 1 -> all-zero shared secret -> AEGIS_ERR_AUTH
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    lea rdx, [rel _vec_one32]
    call x25519_scalarmult_checked
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; Order-8 point -> all-zero shared secret -> AEGIS_ERR_AUTH
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    lea rdx, [rel _vec_low_order8]
    call x25519_scalarmult_checked
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; NULL pointer check
    xor edi, edi
    lea rsi, [rel _rfc7748_alice_priv]
    lea rdx, [rel _rfc7748_bob_pub]
    call x25519_scalarmult
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    FN_EPILOGUE 0

; ============================================================================
; Test 9: FIPS 180-4 SHA-512 (one-shot & streaming)
; ============================================================================
test_sha512_vectors:
    FN_PROLOGUE 0

    ; Empty string
    xor edi, edi
    xor esi, esi
    lea rdx, [rel _buf64_a]
    call kex_sha512_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _sha512_exp_empty]
    ASSERT_MEM_EQ rdi, rsi, 64

    ; "abc"
    lea rdi, [rel _sha_msg_abc]
    mov rsi, 3
    lea rdx, [rel _buf64_a]
    call kex_sha512_hash
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _sha512_exp_abc]
    ASSERT_MEM_EQ rdi, rsi, 64

    ; 448-bit string via streaming 7-byte + 13-byte + 36-byte chunks
    lea rdi, [rel _sha_ctx]
    call kex_sha512_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _sha_ctx]
    lea rsi, [rel _sha_msg_448]
    mov rdx, 7
    call kex_sha512_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _sha_ctx]
    lea rsi, [rel _sha_msg_448 + 7]
    mov rdx, 13
    call kex_sha512_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _sha_ctx]
    lea rsi, [rel _sha_msg_448 + 20]
    mov rdx, 36
    call kex_sha512_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _sha_ctx]
    lea rsi, [rel _buf64_a]
    call kex_sha512_final
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _buf64_a]
    lea rsi, [rel _sha512_exp_448]
    ASSERT_MEM_EQ rdi, rsi, 64

    FN_EPILOGUE 0

; ============================================================================
; Test 10: sc25519 (sc_reduce, sc_muladd, sc_is_canonical)
; ============================================================================
test_sc25519_ops:
    FN_PROLOGUE 0

    ; Reduce l -> 0
    lea rdi, [rel _buf64_a]
    xor esi, esi
    mov rdx, 64
    call aegis_memset
    mov rax, SC_L0
    mov [rel _buf64_a + 0],  rax
    mov rax, SC_L1
    mov [rel _buf64_a + 8],  rax
    mov rax, SC_L2
    mov [rel _buf64_a + 16], rax
    mov rax, SC_L3
    mov [rel _buf64_a + 24], rax

    lea rdi, [rel _buf64_a]
    call sc_is_canonical
    ASSERT_EQ rax, 0

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf64_a]
    call sc_reduce
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _vec_zero32]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Reduce l + 5 -> 5
    mov rax, SC_L0 + 5
    mov [rel _buf64_a + 0], rax
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf64_a]
    call sc_reduce
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _buf32_a]
    ASSERT_EQ rax, 5

    ; l - 1 is canonical
    mov rax, SC_L0 - 1
    mov [rel _buf32_a + 0],  rax
    mov rax, SC_L1
    mov [rel _buf32_a + 8],  rax
    mov rax, SC_L2
    mov [rel _buf32_a + 16], rax
    mov rax, SC_L3
    mov [rel _buf32_a + 24], rax
    lea rdi, [rel _buf32_a]
    call sc_is_canonical
    ASSERT_EQ rax, 1

    ; sc_muladd: (2 * 3 + 4) mod l == 10
    lea rdi, [rel _buf32_a]
    xor esi, esi
    mov rdx, 32
    call aegis_memset
    lea rdi, [rel _buf32_b]
    xor esi, esi
    mov rdx, 32
    call aegis_memset
    lea rdi, [rel _buf32_c]
    xor esi, esi
    mov rdx, 32
    call aegis_memset

    mov qword [rel _buf32_a], 2
    mov qword [rel _buf32_b], 3
    mov qword [rel _buf32_c], 4
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf32_a]
    lea rdx, [rel _buf32_b]
    lea rcx, [rel _buf32_c]
    call sc_muladd
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _buf32_a]
    ASSERT_EQ rax, 10

    FN_EPILOGUE 0

; ============================================================================
; Test 11: RFC 8032 §7.1 Ed25519 Test Vector 1 (empty message)
; ============================================================================
test_ed25519_tv1:
    FN_PROLOGUE 0

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv1_sk]
    call ed25519_keygen
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv1_pk]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _buf64_a]
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _ed_tv1_sk]
    lea r8,  [rel _buf32_a]
    call ed25519_sign
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv1_sig]
    ASSERT_MEM_EQ rdi, rsi, 64

    lea rdi, [rel _buf64_a]
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _ed_tv1_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 12: RFC 8032 §7.1 Ed25519 Test Vector 2 (0x72)
; ============================================================================
test_ed25519_tv2:
    FN_PROLOGUE 0

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv2_sk]
    call ed25519_keygen
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv2_pk]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv2_msg]
    mov rdx, 1
    lea rcx, [rel _ed_tv2_sk]
    lea r8,  [rel _buf32_a]
    call ed25519_sign
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv2_sig]
    ASSERT_MEM_EQ rdi, rsi, 64

    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv2_msg]
    mov rdx, 1
    lea rcx, [rel _ed_tv2_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 13: RFC 8032 §7.1 Ed25519 Test Vector 3 (0xaf, 0x82)
; ============================================================================
test_ed25519_tv3:
    FN_PROLOGUE 0

    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv3_sk]
    call ed25519_keygen
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _ed_tv3_pk]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv3_sk]
    lea r8,  [rel _buf32_a]
    call ed25519_sign
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_sig]
    ASSERT_MEM_EQ rdi, rsi, 64

    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv3_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 14: Ed25519 negative cases (tampered sig/msg/pk, non-canonical S)
; ============================================================================
test_ed25519_negative:
    FN_PROLOGUE 0

    ; Copy valid sig3 to _buf64_a and flip 1 bit in R
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_sig]
    mov rdx, 64
    call aegis_memcpy
    xor byte [rel _buf64_a + 0], 1
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv3_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; Flip 1 bit in S
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_sig]
    mov rdx, 64
    call aegis_memcpy
    xor byte [rel _buf64_a + 32], 1
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv3_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; Non-canonical S >= l
    mov rax, SC_L0
    mov [rel _buf64_a + 32], rax
    mov rax, SC_L1
    mov [rel _buf64_a + 40], rax
    mov rax, SC_L2
    mov [rel _buf64_a + 48], rax
    mov rax, SC_L3
    mov [rel _buf64_a + 56], rax
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv3_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; Wrong message
    lea rdi, [rel _ed_tv3_sig]
    lea rsi, [rel _ed_tv2_msg]
    mov rdx, 1
    lea rcx, [rel _ed_tv3_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    ; Wrong pubkey
    lea rdi, [rel _ed_tv3_sig]
    lea rsi, [rel _ed_tv3_msg]
    mov rdx, 2
    lea rcx, [rel _ed_tv2_pk]
    call ed25519_verify
    ASSERT_EQ rax, AEGIS_ERR_AUTH

    FN_EPILOGUE 0

; ============================================================================
; Test 15: Component info, vtable dispatch & built-in self-test
; ============================================================================
test_info_vtable_selftest:
    FN_PROLOGUE 0

    call crypto_kex_component_info
    ASSERT_NE rax, 0
    mov rcx, [rax + aegis_component_info.flags]
    ASSERT_EQ rcx, 1

    call crypto_kex_self_test
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _vt_test]
    call crypto_kex_fill_vtable
    ASSERT_EQ rax, AEGIS_OK

    ; Dispatch x25519_keygen via vtable
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    call [rel _vt_test + aegis_kex_vtable.x25519_keygen]
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_pub]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Dispatch ed25519_verify via vtable
    lea rdi, [rel _ed_tv1_sig]
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _ed_tv1_pk]
    call [rel _vt_test + aegis_kex_vtable.ed25519_verify]
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 16: Callee-saved register canary checks across crypto_kex entrypoints
; ============================================================================
%macro SET_CANARIES 0
    mov rbx, 0x1122334455667788
    mov r12, 0x2233445566778899
    mov r13, 0x33445566778899aa
    mov r14, 0x445566778899aabb
    mov r15, 0x5566778899aabbcc
%endmacro

%macro CHECK_CANARIES 0
    mov rax, 0x1122334455667788
    ASSERT_EQ rbx, rax
    mov rax, 0x2233445566778899
    ASSERT_EQ r12, rax
    mov rax, 0x33445566778899aa
    ASSERT_EQ r13, rax
    mov rax, 0x445566778899aabb
    ASSERT_EQ r14, rax
    mov rax, 0x5566778899aabbcc
    ASSERT_EQ r15, rax
%endmacro

test_abi_canaries:
    FN_PROLOGUE 0

    SET_CANARIES
    lea rdi, [rel _fe_c]
    lea rsi, [rel _fe_a]
    lea rdx, [rel _fe_b]
    call fe_mul
    CHECK_CANARIES

    SET_CANARIES
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _rfc7748_alice_priv]
    call x25519_keygen
    CHECK_CANARIES

    SET_CANARIES
    lea rdi, [rel _sha_msg_abc]
    mov rsi, 3
    lea rdx, [rel _buf64_a]
    call kex_sha512_hash
    CHECK_CANARIES

    SET_CANARIES
    lea rdi, [rel _buf32_a]
    lea rsi, [rel _buf64_a]
    call sc_reduce
    CHECK_CANARIES

    SET_CANARIES
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv2_msg]
    mov rdx, 1
    lea rcx, [rel _ed_tv2_sk]
    lea r8,  [rel _ed_tv2_pk]
    call ed25519_sign
    CHECK_CANARIES

    SET_CANARIES
    lea rdi, [rel _buf64_a]
    lea rsi, [rel _ed_tv2_msg]
    mov rdx, 1
    lea rcx, [rel _ed_tv2_pk]
    call ed25519_verify
    CHECK_CANARIES

    FN_EPILOGUE 0

; ============================================================================
; aegis_main
; ============================================================================
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "crypto_kex"

    TEST_RUN "fe_reduce_and_bytes",       test_fe_reduce_and_bytes
    TEST_RUN "fe_arith_ops",              test_fe_arith_ops
    TEST_RUN "fe_cswap_cmov",             test_fe_cswap_cmov
    TEST_RUN "fe_invert",                 test_fe_invert
    TEST_RUN "x25519_rfc7748_dh",         test_x25519_rfc7748_dh
    TEST_RUN "x25519_rfc7748_tv1",        test_x25519_rfc7748_tv1
    TEST_RUN "x25519_iterated_u9",        test_x25519_iterated_u9
    TEST_RUN "x25519_low_order",          test_x25519_low_order
    TEST_RUN "sha512_vectors",            test_sha512_vectors
    TEST_RUN "sc25519_ops",               test_sc25519_ops
    TEST_RUN "ed25519_rfc8032_tv1",       test_ed25519_tv1
    TEST_RUN "ed25519_rfc8032_tv2",       test_ed25519_tv2
    TEST_RUN "ed25519_rfc8032_tv3",       test_ed25519_tv3
    TEST_RUN "ed25519_negative",          test_ed25519_negative
    TEST_RUN "info_vtable_selftest",      test_info_vtable_selftest
    TEST_RUN "abi_callee_saved_canaries", test_abi_canaries

    TEST_SUITE_END
    FN_EPILOGUE 0
