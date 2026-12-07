; ============================================================================
; src/crypto_aead/crypto_aead.inc — AegisWS AEAD Structs, Constants & Macros
; ============================================================================
; Baseline ISA : x86-64 + SSE2 only (no AVX, AVX2, AES-NI, PCLMULQDQ, SSSE3)
; Calling Conv : Canonical internal SysV AMD64 (rdi, rsi, rdx, rcx, r8, r9)
;                Stack args (arg6+) pushed right-to-left, 16-byte aligned.
;                Return status in rax (>= 0 OK, < 0 AEGIS_ERR_*).
; ============================================================================
%ifndef AEGIS_CRYPTO_AEAD_INC
%define AEGIS_CRYPTO_AEAD_INC

%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; Algorithm Sizes & Architectural Limits
; ----------------------------------------------------------------------------
%define CHACHA20_KEY_LEN                32
%define CHACHA20_NONCE_LEN              12
%define CHACHA20_BLOCK_LEN              64
%define CHACHA20_STATE_WORDS            16
%define CHACHA20_ROUNDS                 20
%define CHACHA20_DOUBLE_ROUNDS          10
%define CHACHA20_MAX_CTR                0xFFFFFFFF

%define POLY1305_KEY_LEN                32
%define POLY1305_R_LEN                  16
%define POLY1305_PAD_LEN                16
%define POLY1305_TAG_LEN                16
%define POLY1305_BLOCK_LEN              16

%define AES128_KEY_LEN                  16
%define AES128_BLOCK_LEN                16
%define AES128_ROUNDS                   10
%define AES128_ROUND_KEYS_COUNT         11
%define AES128_RK_LEN                   176

%define GCM_IV_DEFAULT_LEN              12
%define GCM_BLOCK_LEN                   16
%define GCM_TAG_LEN                     16
%define GCM_SHOUP_ENTRIES               16
%define GCM_SHOUP_TABLE_LEN             256
; NIST SP 800-38D max plaintext length: 2^39 - 256 bits = 2^36 - 32 bytes
%define GCM_MAX_PT_LEN                  0x0000000FFFFFFFF0
; Wait: (1 << 36) - 32 = 0x1000000000 - 0x20 = 0x0000000FFFFFFFE0
%undef GCM_MAX_PT_LEN
%define GCM_MAX_PT_LEN                  0x0000000FFFFFFFE0
; Max IV byte length such that iv_len * 8 fits in uint64: (1 << 61) - 1
%define GCM_MAX_IV_LEN                  0x1FFFFFFFFFFFFFFF

%define AEAD_MAX_KEY_LEN                32
%define AEAD_NONCE_LEN                  12
%define AEAD_TAG_LEN                    16

; ----------------------------------------------------------------------------
; Context & Dispatch Flags
; ----------------------------------------------------------------------------
%define AEAD_FLAG_INITIALIZED           0x00000001
%define AEAD_FLAG_FINALIZED             0x00000002
%define AEAD_FLAG_CONSTTIME             0x00000004
%define AEAD_FLAG_SSE2                  0x00000008
%define AEAD_FLAG_AAD_STARTED           0x00000010
%define AEAD_FLAG_CRYPT_STARTED         0x00000020
%define AEAD_FLAG_FAILED                0x00000040

; GCM streaming phase machine
%define GCM_PHASE_UNINIT                0
%define GCM_PHASE_INIT                  1
%define GCM_PHASE_AAD                   2
%define GCM_PHASE_ENCRYPT               3
%define GCM_PHASE_DECRYPT               4
%define GCM_PHASE_FINALIZED             5

; Component metadata flags
%define CRYPTO_AEAD_CAP_CHACHA20        0x00000001
%define CRYPTO_AEAD_CAP_POLY1305        0x00000002
%define CRYPTO_AEAD_CAP_AES128_GCM      0x00000004
%define CRYPTO_AEAD_CAP_SSE2            0x00000008
%define CRYPTO_AEAD_CAP_CONSTTIME       0x00000010

; ----------------------------------------------------------------------------
; aegis_chacha_ctx (208 bytes)
;   Streaming ChaCha20 state with cached 64-byte keystream block and counter
;   overflow tracking.
; ----------------------------------------------------------------------------
struc aegis_chacha_ctx
    .state:         resd 16             ; 0x000: 16x32-bit ChaCha20 matrix
    .keystream:     resb 64             ; 0x040: buffered keystream block
    .ks_offset:     resq 1              ; 0x080: consumed bytes in .keystream [0..64]
    .blocks_rem:    resq 1              ; 0x088: remaining 32-bit blocks before wrap
    .flags:         resq 1              ; 0x090: AEAD_FLAG_*
    .reserved:      resb 56             ; 0x098: zero-padded alignment space
endstruc
%define AEGIS_CHACHA_CTX_SIZE 208

; ----------------------------------------------------------------------------
; aegis_poly_ctx (128 bytes)
;   Poly1305 one-time authenticator state using 3x64-bit limbs modulo 2^130 - 5.
;   h = h[0] + h[1]*2^64 + h[2]*2^128; r = r[0] + r[1]*2^64 (clamped).
;   s1 = 5 * (r[1] >> 2) precomputed for modular reduction of h*r1*2^64.
; ----------------------------------------------------------------------------
struc aegis_poly_ctx
    .r:             resq 2              ; 0x000: clamped r0, r1 (r1 & 3 == 0)
    .s1:            resq 1              ; 0x010: precomputed 5 * (r1 >> 2)
    .h:             resq 3              ; 0x018: accumulator limbs h0, h1, h2
    .pad:           resq 2              ; 0x030: secret one-time pad s0, s1
    .buf:           resb 16             ; 0x040: partial block buffer
    .buf_len:       resq 1              ; 0x050: valid bytes in .buf [0..15]
    .total_len:     resq 1              ; 0x058: total bytes fed via update
    .flags:         resq 1              ; 0x060: AEAD_FLAG_*
    .reserved:      resb 24             ; 0x068: padding to 128 bytes
endstruc
%define AEGIS_POLY_CTX_SIZE 128

; ----------------------------------------------------------------------------
; aegis_aes128_ctx (192 bytes)
;   Expanded AES-128 key schedule (11 x 16-byte round keys in FIPS 197 order).
; ----------------------------------------------------------------------------
struc aegis_aes128_ctx
    .rk:            resb 176            ; 0x000: 11 round keys (16B each)
    .rounds:        resd 1              ; 0x0B0: 10 for AES-128
    .flags:         resd 1              ; 0x0B4: AEAD_FLAG_*
    .reserved:      resq 1              ; 0x0B8: alignment pad to 192 bytes
endstruc
%define AEGIS_AES128_CTX_SIZE 192

; ----------------------------------------------------------------------------
; aegis_aes_gcm_ctx (608 bytes)
;   Full streaming AES-128-GCM context with Shoup 4-bit GF(2^128) table,
;   J0/ICB counter state, E_K(J0) mask, and buffered AAD/CT accumulators.
; ----------------------------------------------------------------------------
struc aegis_aes_gcm_ctx
    .aes:           resb AEGIS_AES128_CTX_SIZE  ; 0x000: AES-128 round keys (192B)
    .h_subkey:      resb 16                     ; 0x0C0: H = E_K(0^128)
    .h_table:       resb 256                    ; 0x0D0: 16x16B Shoup 4-bit table
    .j0:            resb 16                     ; 0x1D0: initial counter block J0
    .ctr:           resb 16                     ; 0x1E0: active GCTR counter block
    .ek0:           resb 16                     ; 0x1F0: E_K(J0) tag blinding block
    .ghash_y:       resb 16                     ; 0x200: running GHASH state Y
    .aad_buf:       resb 16                     ; 0x210: partial AAD block
    .ct_buf:        resb 16                     ; 0x220: partial CT block
    .aad_len:       resq 1                      ; 0x230: total AAD bytes fed
    .ct_len:        resq 1                      ; 0x238: total ciphertext bytes fed
    .aad_buf_len:   resq 1                      ; 0x240: partial AAD byte count
    .ct_buf_len:    resq 1                      ; 0x248: partial CT byte count
    .phase:         resq 1                      ; 0x250: GCM_PHASE_*
    .flags:         resq 1                      ; 0x258: AEAD_FLAG_*
endstruc
%define AEGIS_AES_GCM_CTX_SIZE 608

; ----------------------------------------------------------------------------
; aegis_aead_ctx (768 bytes)
;   Cipher-agnostic reusable AEAD context holding key material and cached
;   subkey state (e.g., expanded AES-128 schedule + GHASH H table).
; ----------------------------------------------------------------------------
struc aegis_aead_ctx
    .cipher_id:     resd 1              ; 0x000: AEGIS_CIPHER_*
    .flags:         resd 1              ; 0x004: AEAD_FLAG_*
    .key:           resb 32             ; 0x008: raw key bytes
    .iv:            resb 12             ; 0x028: base static IV (TLS 1.3)
    .reserved0:     resd 1              ; 0x034: pad
    .seq:           resq 1              ; 0x038: optional sequence counter
    .seq_limit:     resq 1              ; 0x040: sequence ceiling (0 = unlimited)
    .state_mem:     resb 696            ; 0x048: cipher-specific cached state
endstruc
%define AEGIS_AEAD_CTX_SIZE 768

; ----------------------------------------------------------------------------
; External core helpers (target/core/mem.asm)
; ----------------------------------------------------------------------------
extern aegis_memcpy
extern aegis_memset
%ifndef AEGIS_CORE_TEST_INC
extern aegis_consttime_eq
%endif
extern aegis_zeroize
extern aegis_bswap32
extern aegis_bswap64

; ----------------------------------------------------------------------------
; Exported crypto_aead API declarations (for cross-file linkage within module)
; ----------------------------------------------------------------------------
%ifndef CRYPTO_AEAD_NO_EXTERNS
extern crypto_aead_component_info
extern crypto_aead_fill_vtable
extern crypto_aead_cipher_info
extern crypto_aead_validate_key_material
extern crypto_aead_key_material_init
extern crypto_aead_key_material_zeroize

extern chacha20_block_scalar
extern chacha20_block_sse2
extern chacha20_block
extern chacha20_xor_stream
extern chacha20_ctx_init
extern chacha20_ctx_seek
extern chacha20_ctx_xor
extern chacha20_ctx_zeroize

extern poly1305_init
extern poly1305_update
extern poly1305_pad16
extern poly1305_reduce_canonical
extern poly1305_final
extern poly1305_mac
extern poly1305_zeroize
extern chacha20_poly1305_seal
extern chacha20_poly1305_open

extern aes128_sbox_ct_byte
extern aes128_expand_key
extern aes128_encrypt_block
extern aes128_encrypt_block_ct
extern aes128_inc32
extern aes128_ctr_xor
extern aes128_ctr_xor_ct
extern aes128_ctx_zeroize

extern gf128_mul
extern gf128_precompute_4bit
extern gf128_mul_4bit_ct
extern ghash_compute
extern aes128_gcm_compute_j0
extern aes128_gcm_init
extern aes128_gcm_update_aad
extern aes128_gcm_encrypt_update
extern aes128_gcm_decrypt_update
extern aes128_gcm_final
extern aes128_gcm_zeroize
extern aes128_gcm_seal
extern aes128_gcm_open

extern aegis_aead_seal
extern aegis_aead_open
extern aegis_aead_build_tls13_nonce
extern aegis_aead_ctx_init
extern aegis_aead_ctx_seal
extern aegis_aead_ctx_open
extern aegis_aead_ctx_zeroize
%endif

%endif ; AEGIS_CRYPTO_AEAD_INC
