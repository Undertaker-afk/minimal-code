; ============================================================================
; src/crypto_hash/info.asm — Module metadata, vtable & self-test for crypto_hash
; ============================================================================
; Module: crypto_hash (Worker w1)
;
; Overview:
;   Pure x86-64 + SSE2 implementation of cryptographic hash functions, keyed
;   MACs, HKDF, and TLS 1.3 key schedule derivation for AegisWS.
;
; File Map:
;   crypto_hash.inc  - Constants, struct layouts (sha256_ctx, sha1_ctx,
;                      hmac_sha256_ctx, hmac_sha1_ctx), CH_PROLOGUE/EPILOGUE
;   info.asm         - Component metadata, aegis_hash_vtable wiring, KAT check
;   sha256.asm       - FIPS 180-4 SHA-256 (init/update/final/hash/clone/slice)
;   sha1.asm         - FIPS 180-4 / RFC 3174 SHA-1 (init/update/final/hash/clone)
;   hmac.asm         - RFC 2104 / RFC 4231 HMAC-SHA256 & HMAC-SHA1
;   hkdf.asm         - RFC 5869 HKDF & RFC 8446 §7.1 TLS 1.3 key schedule
;   digest_util.asm  - Constant-time digest comparison, hex codec, stack wipe
;
; Public Symbols:
;   Metadata & Dispatch:
;     crypto_hash_component_info, crypto_hash_fill_vtable,
;     crypto_hash_get_vtable, crypto_hash_algorithm_digest_size,
;     crypto_hash_algorithm_block_size, crypto_hash_self_test
;   SHA-256:
;     sha256_init, sha256_compress_block, sha256_compress_blocks,
;     sha256_update, sha256_final, sha256_hash, sha256_clone, sha256_zeroize,
;     sha256_hash_buf, sha256_hash_slice, sha256_update_slice
;   SHA-1:
;     sha1_init, sha1_compress_block, sha1_compress_blocks,
;     sha1_update, sha1_final, sha1_hash, sha1_clone, sha1_zeroize,
;     sha1_hash_slice
;   HMAC:
;     hmac_sha256_init, hmac_sha256_update, hmac_sha256_final, hmac_sha256,
;     hmac_sha256_zeroize, hmac_sha256_verify,
;     hmac_sha1_init, hmac_sha1_update, hmac_sha1_final, hmac_sha1,
;     hmac_sha1_zeroize
;   HKDF & TLS 1.3:
;     hkdf_extract, hkdf_expand, hkdf_expand_label, tls13_derive_secret,
;     derive_secret, tls13_derive_secret_msg, tls13_derive_traffic_keys,
;     tls13_finished_key, tls13_key_update_secret
;   Utilities:
;     crypto_digest_eq, crypto_hex_encode, crypto_hex_decode,
;     crypto_wipe_stack, crypto_zeroize, crypto_xor_bytes
;
; Struct Layouts (defined in crypto_hash.inc):
;   sha256_ctx       (112B): state[8]dd(0), total_bytes(32), buf_len(40), buf(48)
;   sha1_ctx         (112B): state[5]dd(0), rsvd0(20), total(24), len(32), buf(40)
;   hmac_sha256_ctx  (224B): inner sha256_ctx(0), outer sha256_ctx(112)
;   hmac_sha1_ctx    (224B): inner sha1_ctx(0),   outer sha1_ctx(112)
;
; Register & ABI Contract:
;   - All functions accept SysV AMD64 internal arguments: rdi, rsi, rdx, rcx, r8, r9
;     (and 7th argument on stack [rsp + 8] at entry for hkdf_expand_label).
;   - Return status or value in rax (AEGIS_OK = 0 or >= 0 on success, < 0 err).
;   - Every exported function preserves rbx, rbp, r12..r15, rdi, rsi, and on
;     Win64 xmm6..xmm15 when touched (via CH_PROLOGUE / CH_PROLOGUE_SSE).
;   - Zeroizes sensitive stack buffers and HMAC/hash contexts on completion.
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_INFO
%include "crypto_hash.inc"

section .rodata
_ch_name_str:       db "crypto_hash", 0
_ch_version_str:    db "1.0.0-aegisws", 0

; Built-in self-test vectors (NIST FIPS 180-4 & RFC 4231)
_kat_abc:           db "abc"
_kat_sha256_abc:
    db 0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea
    db 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23
    db 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c
    db 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad

_kat_sha1_abc:
    db 0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a
    db 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c
    db 0x9c, 0xd0, 0xd8, 0x9d

_kat_hmac_key:      db "Jefe"
_kat_hmac_msg:      db "what do ya want for nothing?"
_kat_hmac_sha256_exp:
    db 0x5b, 0xdc, 0xc1, 0x46, 0xbf, 0x60, 0x75, 0x4e
    db 0x6a, 0x04, 0x24, 0x26, 0x08, 0x95, 0x75, 0xc7
    db 0x5a, 0x00, 0x3f, 0x08, 0x9d, 0x27, 0x39, 0x83
    db 0x9d, 0xec, 0x58, 0xb9, 0x64, 0xec, 0x38, 0x43

section .bss
    alignb 16
_ch_comp_info:      resb AEGIS_COMPONENT_INFO_SIZE
_ch_static_vtable:  resb AEGIS_HASH_VTABLE_SIZE
_ch_info_init:      resq 1
_ch_vtable_init:    resq 1

section .text
global crypto_hash_component_info
global crypto_hash_fill_vtable
global crypto_hash_get_vtable
global crypto_hash_algorithm_digest_size
global crypto_hash_algorithm_block_size
global crypto_hash_self_test

; ============================================================================
; crypto_hash_component_info() -> rax = aegis_component_info*
; ----------------------------------------------------------------------------
; Purpose:   Returns pointer to static module metadata struct.
; Inputs:    None
; Return:    rax = pointer to static aegis_component_info (never NULL)
; Clobbers:  rax (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hash_component_info:
    CH_PROLOGUE 0
    mov rax, [rel _ch_info_init]
    test rax, rax
    jnz .ready

    lea rax, [rel _ch_name_str]
    mov [rel _ch_comp_info + aegis_component_info.name_ptr], rax
    lea rax, [rel _ch_version_str]
    mov [rel _ch_comp_info + aegis_component_info.version_ptr], rax
    mov qword [rel _ch_comp_info + aegis_component_info.loc_hint], 3900
    mov qword [rel _ch_comp_info + aegis_component_info.flags], CRYPTO_HASH_CAP_ALL
    mov qword [rel _ch_info_init], 1

.ready:
    lea rax, [rel _ch_comp_info]
    CH_EPILOGUE 0

; ============================================================================
; crypto_hash_fill_vtable(rdi = aegis_hash_vtable* out_vt) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Populates caller-provided aegis_hash_vtable with module entrypoints.
; Inputs:    rdi = pointer to aegis_hash_vtable (40 bytes)
; Return:    rax = AEGIS_OK (0), or AEGIS_ERR_INVAL (-1) if out_vt == NULL
; Clobbers:  rax (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hash_fill_vtable:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval

    lea rax, [rel sha256_hash]
    mov [rdi + aegis_hash_vtable.sha256_hash], rax
    lea rax, [rel sha1_hash]
    mov [rdi + aegis_hash_vtable.sha1_hash], rax
    lea rax, [rel hmac_sha256]
    mov [rdi + aegis_hash_vtable.hmac_sha256], rax
    lea rax, [rel hkdf_extract]
    mov [rdi + aegis_hash_vtable.hkdf_extract], rax
    lea rax, [rel hkdf_expand_label]
    mov [rdi + aegis_hash_vtable.hkdf_expand_label], rax

    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; crypto_hash_get_vtable() -> rax = const aegis_hash_vtable*
; ----------------------------------------------------------------------------
; Purpose:   Lazily initializes and returns pointer to static hash vtable.
; Inputs:    None
; Return:    rax = pointer to populated static aegis_hash_vtable
; Clobbers:  rax (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hash_get_vtable:
    CH_PROLOGUE 0
    mov rax, [rel _ch_vtable_init]
    test rax, rax
    jnz .ready

    lea rdi, [rel _ch_static_vtable]
    call crypto_hash_fill_vtable
    mov qword [rel _ch_vtable_init], 1

.ready:
    lea rax, [rel _ch_static_vtable]
    CH_EPILOGUE 0

; ============================================================================
; crypto_hash_algorithm_digest_size(rdi = alg_id) -> rax = bytes or err
; ----------------------------------------------------------------------------
; Purpose:   Returns output digest length in bytes for CRYPTO_HASH_ALG_*.
; Inputs:    rdi = algorithm ID
; Return:    rax = 32 (SHA-256/HMAC-SHA256), 20 (SHA-1/HMAC-SHA1), or
;                  AEGIS_ERR_UNSUPPORTED (-18)
; Clobbers:  rax (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hash_algorithm_digest_size:
    CH_PROLOGUE 0
    cmp rdi, CRYPTO_HASH_ALG_SHA256
    je .sz32
    cmp rdi, CRYPTO_HASH_ALG_HMAC_SHA256
    je .sz32
    cmp rdi, CRYPTO_HASH_ALG_SHA1
    je .sz20
    cmp rdi, CRYPTO_HASH_ALG_HMAC_SHA1
    je .sz20
    mov rax, AEGIS_ERR_UNSUPPORTED
    CH_EPILOGUE 0
.sz32:
    mov rax, SHA256_DIGEST_SIZE
    CH_EPILOGUE 0
.sz20:
    mov rax, SHA1_DIGEST_SIZE
    CH_EPILOGUE 0

; ============================================================================
; crypto_hash_algorithm_block_size(rdi = alg_id) -> rax = bytes or err
; ----------------------------------------------------------------------------
; Purpose:   Returns compression block size in bytes for CRYPTO_HASH_ALG_*.
; Inputs:    rdi = algorithm ID
; Return:    rax = 64 for supported algorithms, or AEGIS_ERR_UNSUPPORTED (-18)
; Clobbers:  rax (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hash_algorithm_block_size:
    CH_PROLOGUE 0
    cmp rdi, CRYPTO_HASH_ALG_SHA256
    jb .unsupported
    cmp rdi, CRYPTO_HASH_ALG_HMAC_SHA1
    ja .unsupported
    mov rax, SHA256_BLOCK_SIZE
    CH_EPILOGUE 0
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    CH_EPILOGUE 0

; ============================================================================
; crypto_hash_self_test() -> rax = AEGIS_OK or negative error
; ----------------------------------------------------------------------------
; Purpose:   Executes quick built-in known-answer checks (SHA-256, SHA-1, HMAC).
; Inputs:    None
; Return:    rax = AEGIS_OK (0) on pass, AEGIS_ERR_BAD_MAC (-4) or err on fail
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 64 (32B digest scratch + 32B secondary scratch)
; ============================================================================
crypto_hash_self_test:
    CH_PROLOGUE 64

    ; 1. SHA-256("abc")
    lea rdi, [rel _kat_abc]
    mov rsi, 3
    lea rdx, [rbp + 0]
    call sha256_hash
    test rax, rax
    js .fail_out

    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_sha256_abc]
    mov rdx, SHA256_DIGEST_SIZE
    call crypto_digest_eq
    cmp rax, 1
    jne .fail_kat

    ; 2. SHA-1("abc")
    lea rdi, [rel _kat_abc]
    mov rsi, 3
    lea rdx, [rbp + 0]
    call sha1_hash
    test rax, rax
    js .fail_out

    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_sha1_abc]
    mov rdx, SHA1_DIGEST_SIZE
    call crypto_digest_eq
    cmp rax, 1
    jne .fail_kat

    ; 3. HMAC-SHA256("Jefe", "what do ya want for nothing?")
    lea rdi, [rel _kat_hmac_key]
    mov rsi, 4
    lea rdx, [rel _kat_hmac_msg]
    mov rcx, 28
    lea r8, [rbp + 0]
    call hmac_sha256
    test rax, rax
    js .fail_out

    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_hmac_sha256_exp]
    mov rdx, SHA256_DIGEST_SIZE
    call crypto_digest_eq
    cmp rax, 1
    jne .fail_kat

    lea rdi, [rbp + 0]
    mov rsi, 64
    call crypto_zeroize
    xor eax, eax
    CH_EPILOGUE 64

.fail_kat:
    lea rdi, [rbp + 0]
    mov rsi, 64
    call crypto_zeroize
    mov rax, AEGIS_ERR_BAD_MAC
    CH_EPILOGUE 64

.fail_out:
    mov r12, rax
    lea rdi, [rbp + 0]
    mov rsi, 64
    call crypto_zeroize
    mov rax, r12
    CH_EPILOGUE 64
