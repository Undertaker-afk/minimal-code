; ============================================================================
; tests/crypto_aead/test_crypto_aead.asm — Pure-NASM Test Suite for crypto_aead
; ============================================================================
; Tests:
;   1. Component info, vtable registration, cipher_info, key_material lifecycle
;   2. RFC 8439 §2.3.2 ChaCha20 block (scalar & SSE2)
;   3. RFC 8439 §2.4.2 ChaCha20 stream XOR, chunked ctx XOR, counter overflow
;   4. RFC 8439 §2.5.2 Poly1305 MAC, streaming update, edge states [2^130-5..2^130-1]
;   5. RFC 8439 §2.8.2 AEAD_CHACHA20_POLY1305 seal/open, bad MAC -> zeroize
;   6. FIPS 197 AES-128 block (T-table & algebraic CT), 256-entry CT S-box check
;   7. GF(2^128) 1-bit vs 4-bit Shoup consistency
;   8. NIST SP 800-38D AES-128-GCM (TC1 empty, TC2 16B, TC4 20B AAD/60B PT,
;      TC5 8B IV, 16B IV round-trip, corrupted tag -> AEGIS_ERR_BAD_MAC + zeroize)
;   9. Unified aegis_aead_seal / aegis_aead_open, TLS 1.3 nonce, aegis_aead_ctx,
;      and seq_limit enforcement
;  10. Callee-saved register preservation (rbx, rbp, r12..r15, Win64 xmm6..xmm15)
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"
%include "vtable.inc"
%include "crypto_aead.inc"

DEFINE_OS_ENTRY aegis_main

section .rodata
    align 16

; --- RFC 8439 §2.3.2 ChaCha20 Block Vector ---
rfc_cc_key:
    db 0x00,0x01,0x02,0x03,0x04,0x05,0x06,0x07
    db 0x08,0x09,0x0a,0x0b,0x0c,0x0d,0x0e,0x0f
    db 0x10,0x11,0x12,0x13,0x14,0x15,0x16,0x17
    db 0x18,0x19,0x1a,0x1b,0x1c,0x1d,0x1e,0x1f
rfc_cc_nonce:
    db 0x00,0x00,0x00,0x09,0x00,0x00,0x00,0x4a,0x00,0x00,0x00,0x00
rfc_cc_block_exp:
    db 0x10,0xf1,0xe7,0xe4,0xd1,0x3b,0x59,0x15,0x50,0x0f,0xdd,0x1f,0xa3,0x20,0x71,0xc4
    db 0xc7,0xd1,0xf4,0xc7,0x33,0xc0,0x68,0x03,0x04,0x22,0xaa,0x9a,0xc3,0xd4,0x6c,0x4e
    db 0xd2,0x82,0x64,0x46,0x07,0x9f,0xaa,0x09,0x14,0xc2,0xd7,0x05,0xd9,0x8b,0x02,0xa2
    db 0xb5,0x12,0x9c,0xd1,0xde,0x16,0x4e,0xb9,0xcb,0xd0,0x83,0xe8,0xa2,0x50,0x3c,0x4e

; --- RFC 8439 §2.4.2 ChaCha20 Stream Vector (114 bytes) ---
rfc_cc_stream_nonce:
    db 0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x4a,0x00,0x00,0x00,0x00
rfc_cc_stream_pt:
    db "Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."
rfc_cc_stream_ct_exp:
    db 0x6e,0x2e,0x35,0x9a,0x25,0x68,0xf9,0x80,0x41,0xba,0x07,0x28,0xdd,0x0d,0x69,0x81
    db 0xe9,0x7e,0x7a,0xec,0x1d,0x43,0x60,0xc2,0x0a,0x27,0xaf,0xcc,0xfd,0x9f,0xae,0x0b
    db 0xf9,0x1b,0x65,0xc5,0x52,0x47,0x33,0xab,0x8f,0x59,0x3d,0xab,0xcd,0x62,0xb3,0x57
    db 0x16,0x39,0xd6,0x24,0xe6,0x51,0x52,0xab,0x8f,0x53,0x0c,0x35,0x9f,0x08,0x61,0xd8
    db 0x07,0xca,0x0d,0xbf,0x50,0x0d,0x6a,0x61,0x56,0xa3,0x8e,0x08,0x8a,0x22,0xb6,0x5e
    db 0x52,0xbc,0x51,0x4d,0x16,0xcc,0xf8,0x06,0x81,0x8c,0xe9,0x1a,0xb7,0x79,0x37,0x36
    db 0x5a,0xf9,0x0b,0xbf,0x74,0xa3,0x5b,0xe6,0xb4,0x0b,0x8e,0xed,0xf2,0x78,0x5e,0x42
    db 0x87,0x4d

; --- RFC 8439 §2.5.2 Poly1305 Vector (34 bytes) ---
rfc_poly_otk:
    db 0x85,0xd6,0xbe,0x78,0x57,0x55,0x6d,0x33,0x7f,0x44,0x52,0xfe,0x42,0xd5,0x06,0xa8
    db 0x01,0x03,0x80,0x8a,0xfb,0x0d,0xb2,0xfd,0x4a,0xbf,0xf6,0xaf,0x41,0x49,0xf5,0x1b
rfc_poly_msg:
    db "Cryptographic Forum Research Group"
rfc_poly_tag_exp:
    db 0xa8,0x06,0x1d,0xc1,0x30,0x51,0x36,0xc6,0xc2,0x2b,0x8b,0xaf,0x0c,0x01,0x27,0xa9

; --- RFC 8439 §2.8.2 AEAD_CHACHA20_POLY1305 Vector (114B PT, 12B AAD) ---
rfc_aead_key:
    db 0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87,0x88,0x89,0x8a,0x8b,0x8c,0x8d,0x8e,0x8f
    db 0x90,0x91,0x92,0x93,0x94,0x95,0x96,0x97,0x98,0x99,0x9a,0x9b,0x9c,0x9d,0x9e,0x9f
rfc_aead_nonce:
    db 0x07,0x00,0x00,0x00,0x40,0x41,0x42,0x43,0x44,0x45,0x46,0x47
rfc_aead_aad:
    db 0x50,0x51,0x52,0x53,0xc0,0xc1,0xc2,0xc3,0xc4,0xc5,0xc6,0xc7
rfc_aead_ct_exp:
    db 0xd3,0x1a,0x8d,0x34,0x64,0x8e,0x60,0xdb,0x7b,0x86,0xaf,0xbc,0x53,0xef,0x7e,0xc2
    db 0xa4,0xad,0xed,0x51,0x29,0x6e,0x08,0xfe,0xa9,0xe2,0xb5,0xa7,0x36,0xee,0x62,0xd6
    db 0x3d,0xbe,0xa4,0x5e,0x8c,0xa9,0x67,0x12,0x82,0xfa,0xfb,0x69,0xda,0x92,0x72,0x8b
    db 0x1a,0x71,0xde,0x0a,0x9e,0x06,0x0b,0x29,0x05,0xd6,0xa5,0xb6,0x7e,0xcd,0x3b,0x36
    db 0x92,0xdd,0xbd,0x7f,0x2d,0x77,0x8b,0x8c,0x98,0x03,0xae,0xe3,0x28,0x09,0x1b,0x58
    db 0xfa,0xb3,0x24,0xe4,0xfa,0xd6,0x75,0x94,0x55,0x85,0x80,0x8b,0x48,0x31,0xd7,0xbc
    db 0x3f,0xf4,0xde,0xf0,0x8e,0x4b,0x7a,0x9d,0xe5,0x76,0xd2,0x65,0x86,0xce,0xc6,0x4b
    db 0x61,0x16
rfc_aead_tag_exp:
    db 0x1a,0xe1,0x0b,0x59,0x4f,0x09,0xe2,0x6a,0x7e,0x90,0x2e,0xcb,0xd0,0x60,0x06,0x91

; --- FIPS 197 Appendix B AES-128 Block Vector ---
fips_aes_key:
    db 0x2b,0x7e,0x15,0x16,0x28,0xae,0xd2,0xa6,0xab,0xf7,0x15,0x88,0x09,0xcf,0x4f,0x3c
fips_aes_pt:
    db 0x32,0x43,0xf6,0xa8,0x88,0x5a,0x30,0x8d,0x31,0x31,0x98,0xa2,0xe0,0x37,0x07,0x34
fips_aes_ct_exp:
    db 0x39,0x25,0x84,0x1d,0x02,0xdc,0x09,0xfb,0xdc,0x11,0x85,0x97,0x19,0x6a,0x0b,0x32

; --- NIST SP 800-38D AES-128-GCM Test Cases ---
; TC1: Key=0, IV=0(12B), AAD=empty, PT=empty
gcm_tc1_key: times 16 db 0
gcm_tc1_iv:  times 12 db 0
gcm_tc1_tag_exp:
    db 0x58,0xe2,0xfc,0xce,0xfa,0x7e,0x30,0x61,0x36,0x7f,0x1d,0x57,0xa4,0xe7,0x45,0x5a

; TC2: Key=0, IV=0(12B), AAD=empty, PT=0(16B)
gcm_tc2_pt:  times 16 db 0
gcm_tc2_ct_exp:
    db 0x03,0x88,0xda,0xce,0x60,0xb6,0xa3,0x92,0xf3,0x28,0xc2,0xb9,0x71,0xb2,0xfe,0x78
gcm_tc2_tag_exp:
    db 0xab,0x6e,0x47,0xd4,0x2c,0xec,0x13,0xbd,0xf5,0x3a,0x67,0xb2,0x12,0x57,0xbd,0xdf

; TC4: 12B IV, 20B AAD, 60B PT (unaligned AAD & PT)
gcm_tc4_key:
    db 0xfe,0xff,0xe9,0x92,0x86,0x65,0x73,0x1c,0x6d,0x6a,0x8f,0x94,0x67,0x30,0x83,0x08
gcm_tc4_iv:
    db 0xca,0xfe,0xba,0xbe,0xfa,0xce,0xdb,0xad,0xde,0xca,0xf8,0x88
gcm_tc4_aad:
    db 0xfe,0xed,0xfa,0xce,0xde,0xad,0xbe,0xef,0xfe,0xed,0xfa,0xce,0xde,0xad,0xbe,0xef
    db 0xab,0xad,0xda,0xd2
gcm_tc4_pt:
    db 0xd9,0x31,0x32,0x25,0xf8,0x84,0x06,0xe5,0xa5,0x59,0x09,0xc5,0xaf,0xf5,0x26,0x9a
    db 0x86,0xa7,0xa9,0x53,0x15,0x34,0xf7,0xda,0x2e,0x4c,0x30,0x3d,0x8a,0x31,0x8a,0x72
    db 0x1c,0x3c,0x0c,0x95,0x95,0x68,0x09,0x53,0x2f,0xcf,0x0e,0x24,0x49,0xa6,0xb5,0x25
    db 0xb1,0x6a,0xed,0xf5,0xaa,0x0d,0xe6,0x57,0xba,0x63,0x7b,0x39
gcm_tc4_ct_exp:
    db 0x42,0x83,0x1e,0xc2,0x21,0x77,0x74,0x24,0x4b,0x72,0x21,0xb7,0x84,0xd0,0xd4,0x9c
    db 0xe3,0xaa,0x21,0x2f,0x2c,0x02,0xa4,0xe0,0x35,0xc1,0x7e,0x23,0x29,0xac,0xa1,0x2e
    db 0x21,0xd5,0x14,0xb2,0x54,0x66,0x93,0x1c,0x7d,0x8f,0x6a,0x5a,0xac,0x84,0xaa,0x05
    db 0x1b,0xa3,0x0b,0x39,0x6a,0x0a,0xac,0x97,0x3d,0x58,0xe0,0x91
gcm_tc4_tag_exp:
    db 0x5b,0xc9,0x4f,0xbc,0x32,0x21,0xa5,0xdb,0x94,0xfa,0xe9,0x5a,0xe7,0x12,0x1a,0x47

; TC5: 8B IV (non-12B IV -> GHASH J0), 20B AAD, 60B PT (shares key/aad/pt with TC4)
gcm_tc5_iv:
    db 0xca,0xfe,0xba,0xbe,0xfa,0xce,0xdb,0xad
gcm_tc5_ct_exp:
    db 0x61,0x35,0x3b,0x4c,0x28,0x06,0x93,0x4a,0x77,0x7f,0xf5,0x1f,0xa2,0x2a,0x47,0x55
    db 0x69,0x9b,0x2a,0x71,0x4f,0xcd,0xc6,0xf8,0x37,0x66,0xe5,0xf9,0x7b,0x6c,0x74,0x23
    db 0x73,0x80,0x69,0x00,0xe4,0x9f,0x24,0xb2,0x2b,0x09,0x75,0x44,0xd4,0x89,0x6b,0x42
    db 0x49,0x89,0xb5,0xe1,0xeb,0xac,0x0f,0x07,0xc2,0x3f,0x45,0x98
gcm_tc5_tag_exp:
    db 0x36,0x12,0xd2,0xe7,0x9e,0x3b,0x07,0x85,0x56,0x1b,0xe1,0x4a,0xac,0xa2,0xfc,0xcb

; 16-byte IV for round-trip non-12B IV test
gcm_16b_iv:
    db 0x00,0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff

; Standard S-Box reference for verifying all 256 bytes of aes128_sbox_ct_byte
ref_sbox:
    db 0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76
    db 0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0
    db 0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15
    db 0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75
    db 0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84
    db 0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf
    db 0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8
    db 0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2
    db 0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73
    db 0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb
    db 0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79
    db 0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08
    db 0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a
    db 0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e
    db 0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf
    db 0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16

tls13_static_iv:
    db 0x5b,0xd3,0xc7,0x1b,0x83,0xc0,0x0b,0x95,0x01,0x02,0x03,0x04
tls13_nonce_exp:
    db 0x5b,0xd3,0xc7,0x1b,0x83,0xc0,0x0b,0x95,0x01,0x02,0x03,0x09  ; XOR seq=13 (0x0D) -> 0x04^0x0D = 0x09

zeros_256:
    times 256 db 0

section .bss
    alignb 16
buf_a:          resb 256
buf_b:          resb 256
tag_a:          resb 16
tag_b:          resb 16
vtable_buf:     resb AEGIS_AEAD_VTABLE_SIZE
key_mat_buf:    resb AEGIS_KEY_MATERIAL_SIZE
chacha_ctx_buf: resb AEGIS_CHACHA_CTX_SIZE
poly_ctx_buf:   resb AEGIS_POLY_CTX_SIZE
aes_ctx_buf:    resb AEGIS_AES128_CTX_SIZE
aead_ctx_buf:   resb AEGIS_AEAD_CTX_SIZE
h_table_buf:    resb 256
reg_save_xmm:   resb 160

section .text
global aegis_main

; ============================================================================
; Test 1: Info, VTable, Cipher Info, Key Material Lifecycle
; ============================================================================
test_info_and_vtable:
    FN_PROLOGUE 0

    call crypto_aead_component_info
    ASSERT_NE rax, 0
    mov rbx, [rax + aegis_component_info.flags]
    ASSERT_NE rbx, 0

    lea rdi, [rel vtable_buf]
    call crypto_aead_fill_vtable
    ASSERT_EQ rax, AEGIS_OK
    mov rbx, [rel vtable_buf + aegis_aead_vtable.seal]
    ASSERT_NE rbx, 0
    mov rbx, [rel vtable_buf + aegis_aead_vtable.open]
    ASSERT_NE rbx, 0

    ; Query cipher_info for both ciphers and unsupported
    lea rsi, [rel buf_a + 0]
    lea rdx, [rel buf_a + 8]
    lea rcx, [rel buf_a + 16]
    mov edi, AEGIS_CIPHER_CHACHA20_POLY1305
    call crypto_aead_cipher_info
    ASSERT_EQ rax, AEGIS_OK
    ASSERT_EQ qword [rel buf_a + 0], 32
    ASSERT_EQ qword [rel buf_a + 8], 12
    ASSERT_EQ qword [rel buf_a + 16], 16

    lea rsi, [rel buf_a + 0]
    lea rdx, [rel buf_a + 8]
    lea rcx, [rel buf_a + 16]
    mov edi, AEGIS_CIPHER_AES_128_GCM
    call crypto_aead_cipher_info
    ASSERT_EQ rax, AEGIS_OK
    ASSERT_EQ qword [rel buf_a + 0], 16
    ASSERT_EQ qword [rel buf_a + 8], 12
    ASSERT_EQ qword [rel buf_a + 16], 16

    mov edi, 99
    xor esi, esi
    xor edx, edx
    xor ecx, ecx
    call crypto_aead_cipher_info
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED

    ; key_material_init validation
    lea rdi, [rel key_mat_buf]
    mov esi, AEGIS_CIPHER_AES_128_GCM
    lea rdx, [rel fips_aes_key]
    mov rcx, 32                     ; wrong key length for AES-128
    xor r8d, r8d
    xor r9d, r9d
    call crypto_aead_key_material_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    lea rdi, [rel key_mat_buf]
    mov esi, AEGIS_CIPHER_AES_128_GCM
    lea rdx, [rel fips_aes_key]
    mov rcx, 16
    lea r8, [rel tls13_static_iv]
    mov r9, 5
    call crypto_aead_key_material_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel key_mat_buf]
    call crypto_aead_validate_key_material
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel key_mat_buf]
    call crypto_aead_key_material_zeroize
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 2: RFC 8439 §2.3.2 ChaCha20 Block (Scalar & SSE2)
; ============================================================================
test_chacha20_block_rfc8439:
    FN_PROLOGUE 0

    lea rdi, [rel rfc_cc_key]
    mov esi, 1
    lea rdx, [rel rfc_cc_nonce]
    lea rcx, [rel buf_a]
    call chacha20_block_scalar
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_a]
    lea rsi, [rel rfc_cc_block_exp]
    ASSERT_MEM_EQ rdi, rsi, 64

    lea rdi, [rel rfc_cc_key]
    mov esi, 1
    lea rdx, [rel rfc_cc_nonce]
    lea rcx, [rel buf_b]
    call chacha20_block_sse2
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_b]
    lea rsi, [rel rfc_cc_block_exp]
    ASSERT_MEM_EQ rdi, rsi, 64

    FN_EPILOGUE 0

; ============================================================================
; Test 3: RFC 8439 §2.4.2 ChaCha20 Stream, Chunked CTX, & Counter Overflow
; ============================================================================
test_chacha20_stream_and_overflow:
    FN_PROLOGUE 0

    ; One-shot 114-byte encryption
    lea rdi, [rel rfc_cc_key]
    mov esi, 1
    lea rdx, [rel rfc_cc_stream_nonce]
    lea rcx, [rel rfc_cc_stream_pt]
    lea r8, [rel buf_a]
    mov r9, 114
    call chacha20_xor_stream
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_a]
    lea rsi, [rel rfc_cc_stream_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 114

    ; Streaming ctx across unaligned chunks (17 + 63 + 34 = 114 bytes)
    lea rdi, [rel chacha_ctx_buf]
    lea rsi, [rel rfc_cc_key]
    mov edx, 1
    lea rcx, [rel rfc_cc_stream_nonce]
    call chacha20_ctx_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel chacha_ctx_buf]
    lea rsi, [rel rfc_cc_stream_pt]
    lea rdx, [rel buf_b]
    mov rcx, 17
    call chacha20_ctx_xor
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel chacha_ctx_buf]
    lea rsi, [rel rfc_cc_stream_pt + 17]
    lea rdx, [rel buf_b + 17]
    mov rcx, 63
    call chacha20_ctx_xor
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel chacha_ctx_buf]
    lea rsi, [rel rfc_cc_stream_pt + 80]
    lea rdx, [rel buf_b + 80]
    mov rcx, 34
    call chacha20_ctx_xor
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_b]
    lea rsi, [rel rfc_cc_stream_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 114

    ; 32-bit counter overflow guard: counter = 0xFFFFFFFF allows 64 bytes, rejects 65
    lea rdi, [rel rfc_cc_key]
    mov esi, 0xFFFFFFFF
    lea rdx, [rel rfc_cc_stream_nonce]
    lea rcx, [rel buf_a]
    lea r8, [rel buf_b]
    mov r9, 64
    call chacha20_xor_stream
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel rfc_cc_key]
    mov esi, 0xFFFFFFFF
    lea rdx, [rel rfc_cc_stream_nonce]
    lea rcx, [rel buf_a]
    lea r8, [rel buf_b]
    mov r9, 65
    call chacha20_xor_stream
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW

    lea rdi, [rel chacha_ctx_buf]
    call chacha20_ctx_zeroize
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 4: RFC 8439 §2.5.2 Poly1305 MAC & Edge States [2^130-5 .. 2^130-1]
; ============================================================================
test_poly1305_and_edge_states:
    FN_PROLOGUE 32                  ; [rbp+0..23] = h[3]

    ; One-shot RFC 8439 §2.5.2
    lea rdi, [rel rfc_poly_otk]
    lea rsi, [rel rfc_poly_msg]
    mov rdx, 34
    lea rcx, [rel tag_a]
    call poly1305_mac
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel tag_a]
    lea rsi, [rel rfc_poly_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Streaming split (13 + 21 = 34 bytes)
    lea rdi, [rel poly_ctx_buf]
    lea rsi, [rel rfc_poly_otk]
    call poly1305_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel poly_ctx_buf]
    lea rsi, [rel rfc_poly_msg]
    mov rdx, 13
    call poly1305_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel poly_ctx_buf]
    lea rsi, [rel rfc_poly_msg + 13]
    mov rdx, 21
    call poly1305_update
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel poly_ctx_buf]
    lea rsi, [rel tag_b]
    call poly1305_final
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel tag_b]
    lea rsi, [rel rfc_poly_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Canonical reduction edge states:
    ; 1) h = 2^130 - 5 -> 0
    mov qword [rbp + 0], 0xFFFFFFFFFFFFFFFB
    mov qword [rbp + 8], 0xFFFFFFFFFFFFFFFF
    mov qword [rbp + 16], 3
    mov rdi, rbp
    call poly1305_reduce_canonical
    ASSERT_EQ rax, AEGIS_OK
    ASSERT_EQ qword [rbp + 0], 0
    ASSERT_EQ qword [rbp + 8], 0
    ASSERT_EQ qword [rbp + 16], 0

    ; 2) h = 2^130 - 1 -> 4
    mov qword [rbp + 0], 0xFFFFFFFFFFFFFFFF
    mov qword [rbp + 8], 0xFFFFFFFFFFFFFFFF
    mov qword [rbp + 16], 3
    mov rdi, rbp
    call poly1305_reduce_canonical
    ASSERT_EQ rax, AEGIS_OK
    ASSERT_EQ qword [rbp + 0], 4
    ASSERT_EQ qword [rbp + 8], 0
    ASSERT_EQ qword [rbp + 16], 0

    ; 3) h = 2^130 - 6 -> unchanged
    mov qword [rbp + 0], 0xFFFFFFFFFFFFFFFA
    mov qword [rbp + 8], 0xFFFFFFFFFFFFFFFF
    mov qword [rbp + 16], 3
    mov rdi, rbp
    call poly1305_reduce_canonical
    ASSERT_EQ rax, AEGIS_OK
    mov rax, 0xFFFFFFFFFFFFFFFA
    ASSERT_EQ qword [rbp + 0], rax
    mov rax, 0xFFFFFFFFFFFFFFFF
    ASSERT_EQ qword [rbp + 8], rax
    ASSERT_EQ qword [rbp + 16], 3

    FN_EPILOGUE 32

; ============================================================================
; Test 5: RFC 8439 §2.8.2 AEAD_CHACHA20_POLY1305 Seal / Open / Bad MAC
; ============================================================================
test_chacha20_poly1305_rfc8439:
    FN_PROLOGUE 0

    lea rdi, [rel rfc_aead_key]
    lea rsi, [rel rfc_aead_nonce]
    lea rdx, [rel rfc_aead_aad]
    mov rcx, 12
    lea r8, [rel rfc_cc_stream_pt]
    mov r9, 114
    sub rsp, 16
    lea rax, [rel buf_a]
    mov [rsp + 0], rax
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    call chacha20_poly1305_seal
    add rsp, 16
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_a]
    lea rsi, [rel rfc_aead_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 114
    lea rdi, [rel tag_a]
    lea rsi, [rel rfc_aead_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Open valid
    lea rdi, [rel rfc_aead_key]
    lea rsi, [rel rfc_aead_nonce]
    lea rdx, [rel rfc_aead_aad]
    mov rcx, 12
    lea r8, [rel buf_a]
    mov r9, 114
    sub rsp, 16
    lea rax, [rel tag_a]
    mov [rsp + 0], rax
    lea rax, [rel buf_b]
    mov [rsp + 8], rax
    call chacha20_poly1305_open
    add rsp, 16
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_b]
    lea rsi, [rel rfc_cc_stream_pt]
    ASSERT_MEM_EQ rdi, rsi, 114

    ; Corrupt tag -> AEGIS_ERR_BAD_MAC and pt_out zeroized
    xor byte [rel tag_a + 7], 0x80
    lea rdi, [rel rfc_aead_key]
    lea rsi, [rel rfc_aead_nonce]
    lea rdx, [rel rfc_aead_aad]
    mov rcx, 12
    lea r8, [rel buf_a]
    mov r9, 114
    sub rsp, 16
    lea rax, [rel tag_a]
    mov [rsp + 0], rax
    lea rax, [rel buf_b]
    mov [rsp + 8], rax
    call chacha20_poly1305_open
    add rsp, 16
    ASSERT_EQ rax, AEGIS_ERR_BAD_MAC

    lea rdi, [rel buf_b]
    lea rsi, [rel zeros_256]
    ASSERT_MEM_EQ rdi, rsi, 114

    FN_EPILOGUE 0

; ============================================================================
; Test 6: FIPS 197 AES-128 Block (Fast & Algebraic CT) + 256-Byte CT S-Box
; ============================================================================
test_aes128_fips197:
    FN_PROLOGUE 0

    ; Verify all 256 bytes of algebraic constant-time S-box
    xor r12d, r12d
    lea r13, [rel ref_sbox]
.sbox_loop:
    mov edi, r12d
    call aes128_sbox_ct_byte
    movzx ecx, byte [r13 + r12]
    ASSERT_EQ rax, rcx
    inc r12d
    cmp r12d, 256
    jl .sbox_loop

    lea rdi, [rel aes_ctx_buf]
    lea rsi, [rel fips_aes_key]
    call aes128_expand_key
    ASSERT_EQ rax, AEGIS_OK

    ; Fast T-table encrypt
    lea rdi, [rel aes_ctx_buf]
    lea rsi, [rel fips_aes_pt]
    lea rdx, [rel buf_a]
    call aes128_encrypt_block
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel fips_aes_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Algebraic constant-time encrypt
    lea rdi, [rel aes_ctx_buf]
    lea rsi, [rel fips_aes_pt]
    lea rdx, [rel buf_b]
    call aes128_encrypt_block_ct
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_b]
    lea rsi, [rel fips_aes_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    lea rdi, [rel aes_ctx_buf]
    call aes128_ctx_zeroize
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 7: GF(2^128) 1-bit vs 4-bit Shoup Consistency
; ============================================================================
test_gf128_consistency:
    FN_PROLOGUE 0

    ; Use fips_aes_key as H and fips_aes_pt as X
    lea rdi, [rel fips_aes_key]
    lea rsi, [rel h_table_buf]
    call gf128_precompute_4bit
    ASSERT_EQ rax, AEGIS_OK

    ; 1-bit multiply -> buf_a
    lea rdi, [rel fips_aes_pt]
    lea rsi, [rel fips_aes_key]
    lea rdx, [rel buf_a]
    call gf128_mul
    ASSERT_EQ rax, AEGIS_OK

    ; 4-bit Shoup CT multiply -> buf_b
    lea rdi, [rel buf_b]
    lea rsi, [rel fips_aes_pt]
    mov rdx, 16
    call aegis_memcpy

    lea rdi, [rel buf_b]
    lea rsi, [rel h_table_buf]
    call gf128_mul_4bit_ct
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel buf_a]
    lea rsi, [rel buf_b]
    ASSERT_MEM_EQ rdi, rsi, 16

    FN_EPILOGUE 0

; ============================================================================
; Test 8: NIST SP 800-38D AES-128-GCM (12B IV, 8B IV, 16B IV, Bad MAC)
; ============================================================================
test_aes128_gcm_nist:
    FN_PROLOGUE 0

    ; TC1: 12B IV, empty AAD, empty PT
    lea rdi, [rel gcm_tc1_key]
    lea rsi, [rel gcm_tc1_iv]
    mov rdx, 12
    xor ecx, ecx
    xor r8d, r8d
    xor r9d, r9d
    sub rsp, 32
    mov qword [rsp + 0], 0
    mov qword [rsp + 8], 0
    lea rax, [rel tag_a]
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel tag_a]
    lea rsi, [rel gcm_tc1_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; TC2: 12B IV, empty AAD, 16B PT
    lea rdi, [rel gcm_tc1_key]
    lea rsi, [rel gcm_tc1_iv]
    mov rdx, 12
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [rel gcm_tc2_pt]
    sub rsp, 32
    mov qword [rsp + 0], 16
    lea rax, [rel buf_a]
    mov [rsp + 8], rax
    lea rax, [rel tag_a]
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel gcm_tc2_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 16
    lea rdi, [rel tag_a]
    lea rsi, [rel gcm_tc2_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; TC4: 12B IV, 20B AAD, 60B PT
    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_tc4_iv]
    mov rdx, 12
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel gcm_tc4_pt]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel buf_a]
    mov [rsp + 8], rax
    lea rax, [rel tag_a]
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel gcm_tc4_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 60
    lea rdi, [rel tag_a]
    lea rsi, [rel gcm_tc4_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; TC5: 8B IV (non-12B IV -> general GHASH J0), 20B AAD, 60B PT
    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_tc5_iv]
    mov rdx, 8
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel gcm_tc4_pt]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel buf_a]
    mov [rsp + 8], rax
    lea rax, [rel tag_a]
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel gcm_tc5_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 60
    lea rdi, [rel tag_a]
    lea rsi, [rel gcm_tc5_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Open TC5 valid
    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_tc5_iv]
    mov rdx, 8
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel buf_a]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    lea rax, [rel buf_b]
    mov [rsp + 16], rax
    call aes128_gcm_open
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_b]
    lea rsi, [rel gcm_tc4_pt]
    ASSERT_MEM_EQ rdi, rsi, 60

    ; Corrupt TC5 tag -> AEGIS_ERR_BAD_MAC & pt_out zeroized
    xor byte [rel tag_a + 15], 0x01
    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_tc5_iv]
    mov rdx, 8
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel buf_a]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    lea rax, [rel buf_b]
    mov [rsp + 16], rax
    call aes128_gcm_open
    add rsp, 32
    ASSERT_EQ rax, AEGIS_ERR_BAD_MAC
    lea rdi, [rel buf_b]
    lea rsi, [rel zeros_256]
    ASSERT_MEM_EQ rdi, rsi, 60

    ; 16B IV round-trip
    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_16b_iv]
    mov rdx, 16
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel gcm_tc4_pt]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel buf_a]
    mov [rsp + 8], rax
    lea rax, [rel tag_a]
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel gcm_tc4_key]
    lea rsi, [rel gcm_16b_iv]
    mov rdx, 16
    lea rcx, [rel gcm_tc4_aad]
    mov r8, 20
    lea r9, [rel buf_a]
    sub rsp, 32
    mov qword [rsp + 0], 60
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    lea rax, [rel buf_b]
    mov [rsp + 16], rax
    call aes128_gcm_open
    add rsp, 32
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_b]
    lea rsi, [rel gcm_tc4_pt]
    ASSERT_MEM_EQ rdi, rsi, 60

    FN_EPILOGUE 0

; ============================================================================
; Test 9: Unified AEAD Dispatch, TLS 1.3 Nonce, Cached Context, & Seq Limit
; ============================================================================
test_aead_dispatch_and_ctx:
    FN_PROLOGUE 0

    ; TLS 1.3 nonce derivation
    lea rdi, [rel tls13_static_iv]
    mov rsi, 13
    lea rdx, [rel buf_a]
    call aegis_aead_build_tls13_nonce
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel tls13_nonce_exp]
    ASSERT_MEM_EQ rdi, rsi, 12

    ; Initialize key_mat for AES-128-GCM and dispatch via aegis_aead_seal/open
    lea rdi, [rel key_mat_buf]
    mov esi, AEGIS_CIPHER_AES_128_GCM
    lea rdx, [rel gcm_tc4_key]
    mov rcx, 16
    lea r8, [rel gcm_tc4_iv]
    mov r9, 10
    call crypto_aead_key_material_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel key_mat_buf]
    lea rsi, [rel gcm_tc4_iv]
    lea rdx, [rel gcm_tc4_aad]
    mov rcx, 20
    lea r8, [rel gcm_tc4_pt]
    mov r9, 60
    sub rsp, 16
    lea rax, [rel buf_a]
    mov [rsp + 0], rax
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    call aegis_aead_seal
    add rsp, 16
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel gcm_tc4_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 60
    lea rdi, [rel tag_a]
    lea rsi, [rel gcm_tc4_tag_exp]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Cached aegis_aead_ctx seal + open
    lea rdi, [rel aead_ctx_buf]
    lea rsi, [rel key_mat_buf]
    call aegis_aead_ctx_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel aead_ctx_buf]
    lea rsi, [rel gcm_tc4_iv]
    lea rdx, [rel gcm_tc4_aad]
    mov rcx, 20
    lea r8, [rel gcm_tc4_pt]
    mov r9, 60
    sub rsp, 16
    lea rax, [rel buf_a]
    mov [rsp + 0], rax
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    call aegis_aead_ctx_seal
    add rsp, 16
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_a]
    lea rsi, [rel gcm_tc4_ct_exp]
    ASSERT_MEM_EQ rdi, rsi, 60

    lea rdi, [rel aead_ctx_buf]
    lea rsi, [rel gcm_tc4_iv]
    lea rdx, [rel gcm_tc4_aad]
    mov rcx, 20
    lea r8, [rel buf_a]
    mov r9, 60
    sub rsp, 16
    lea rax, [rel tag_a]
    mov [rsp + 0], rax
    lea rax, [rel buf_b]
    mov [rsp + 8], rax
    call aegis_aead_ctx_open
    add rsp, 16
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel buf_b]
    lea rsi, [rel gcm_tc4_pt]
    ASSERT_MEM_EQ rdi, rsi, 60

    ; Sequence limit enforcement
    mov qword [rel key_mat_buf + aegis_key_material.seq], 10
    lea rdi, [rel key_mat_buf]
    lea rsi, [rel gcm_tc4_iv]
    lea rdx, [rel gcm_tc4_aad]
    mov rcx, 20
    lea r8, [rel gcm_tc4_pt]
    mov r9, 60
    sub rsp, 16
    lea rax, [rel buf_a]
    mov [rsp + 0], rax
    lea rax, [rel tag_a]
    mov [rsp + 8], rax
    call aegis_aead_seal
    add rsp, 16
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT

    lea rdi, [rel aead_ctx_buf]
    call aegis_aead_ctx_zeroize
    ASSERT_EQ rax, AEGIS_OK

    FN_EPILOGUE 0

; ============================================================================
; Test 10: Callee-Saved Register & Win64 XMM6..XMM15 Preservation
; ============================================================================
test_abi_register_preservation:
    FN_PROLOGUE 0

    ; Set sentinel values in callee-saved GPRs
    mov rbx, 0x1111222233334444
    mov r12, 0x5555666677778888
    mov r13, 0x9999aaaabbbbcccc
    mov r14, 0xddddeeeeffff0001
    mov r15, 0x123456789abcdef0

%if AEGIS_WIN64
    ; Set sentinel values in xmm6..xmm15
    mov rax, 0xdeadbeefcafebabe
    movq xmm6, rax
    movq xmm7, rax
    movq xmm8, rax
    movq xmm9, rax
    movq xmm10, rax
    movq xmm11, rax
    movq xmm12, rax
    movq xmm13, rax
    movq xmm14, rax
    movq xmm15, rax
%endif

    ; Call SSE2 ChaCha20 block
    lea rdi, [rel rfc_cc_key]
    mov esi, 1
    lea rdx, [rel rfc_cc_nonce]
    lea rcx, [rel buf_a]
    call chacha20_block_sse2
    ASSERT_EQ rax, AEGIS_OK

    ; Verify GPRs
    mov rax, 0x1111222233334444
    ASSERT_EQ rbx, rax
    mov rax, 0x5555666677778888
    ASSERT_EQ r12, rax
    mov rax, 0x9999aaaabbbbcccc
    ASSERT_EQ r13, rax
    mov rax, 0xddddeeeeffff0001
    ASSERT_EQ r14, rax
    mov rax, 0x123456789abcdef0
    ASSERT_EQ r15, rax

%if AEGIS_WIN64
    mov rcx, 0xdeadbeefcafebabe
    movq rax, xmm6
    ASSERT_EQ rax, rcx
    movq rax, xmm7
    ASSERT_EQ rax, rcx
    movq rax, xmm8
    ASSERT_EQ rax, rcx
    movq rax, xmm9
    ASSERT_EQ rax, rcx
    movq rax, xmm10
    ASSERT_EQ rax, rcx
    movq rax, xmm11
    ASSERT_EQ rax, rcx
    movq rax, xmm12
    ASSERT_EQ rax, rcx
    movq rax, xmm13
    ASSERT_EQ rax, rcx
    movq rax, xmm14
    ASSERT_EQ rax, rcx
    movq rax, xmm15
    ASSERT_EQ rax, rcx
%endif

    FN_EPILOGUE 0

; ============================================================================
; Entry Point: aegis_main() -> rax = 0 if all tests pass, 1 otherwise
; ============================================================================
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "crypto_aead"

    TEST_RUN "info_and_vtable",          test_info_and_vtable
    TEST_RUN "chacha20_block_rfc8439",   test_chacha20_block_rfc8439
    TEST_RUN "chacha20_stream_overflow", test_chacha20_stream_and_overflow
    TEST_RUN "poly1305_edge_states",     test_poly1305_and_edge_states
    TEST_RUN "chacha20_poly1305_aead",   test_chacha20_poly1305_rfc8439
    TEST_RUN "aes128_fips197_ct_sbox",   test_aes128_fips197
    TEST_RUN "gf128_1bit_vs_4bit",       test_gf128_consistency
    TEST_RUN "aes128_gcm_nist_sp800_38d",test_aes128_gcm_nist
    TEST_RUN "aead_dispatch_and_ctx",    test_aead_dispatch_and_ctx
    TEST_RUN "abi_register_preservation",test_abi_register_preservation

    TEST_SUITE_END
    FN_EPILOGUE 0
