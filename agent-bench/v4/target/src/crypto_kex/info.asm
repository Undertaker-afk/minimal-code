; ============================================================================
; src/crypto_kex/info.asm — Module metadata, vtable & self-test for crypto_kex
; ============================================================================
; Module: crypto_kex (Worker w2)
;
; Overview:
;   Pure x86-64 + SSE2 implementation of Curve25519 / X25519 key exchange,
;   Ed25519 digital signatures, GF(2^255 - 19) field arithmetic, scalar
;   arithmetic mod l, and self-contained SHA-512 for AegisWS TLS 1.3.
;
; File Map:
;   crypto_kex.inc  - Constants, 5x51-bit limb invariants, stack frame sizes,
;                     struct layouts (fe25519, ge_p2, ge_p3, ge_p1p1,
;                     ge_precomp, ge_cached, kex_sha512_ctx), Barrett MU
;   info.asm        - Component metadata, aegis_kex_vtable wiring, KAT check
;   fe25519.asm     - GF(2^255 - 19) field arithmetic (add, sub, neg, mul, sq,
;                     sq2, mul121666, cswap, cmov, reduce, frombytes, tobytes,
;                     iszero, isnegative, pow22523, invert)
;   x25519.asm      - RFC 7748 X25519 scalar clamping, constant-time 255-step
;                     Montgomery ladder, keygen, low-order all-zero check
;   sha512.asm      - Self-contained FIPS 180-4 SHA-512 (init/update/final/
;                     compress/hash/zeroize)
;   sc25519.asm     - Scalar arithmetic mod l (Barrett sc_reduce, sc_muladd,
;                     sc_is_canonical)
;   ed25519.asm     - Extended Twisted Edwards point ops & RFC 8032 Ed25519
;                     keygen, sign, verify
;
; Public Symbols:
;   Metadata & Dispatch:
;     crypto_kex_component_info, crypto_kex_fill_vtable,
;     crypto_kex_get_vtable, crypto_kex_self_test
;   Field Arithmetic (fe25519):
;     fe_0, fe_1, fe_copy, fe_cmov, fe_cswap, fe_add, fe_sub, fe_neg,
;     fe_carry, fe_mul, fe_sq, fe_sq2, fe_mul121666, fe_reduce,
;     fe_frombytes, fe_tobytes, fe_iszero, fe_isnegative, fe_pow22523,
;     fe_invert
;   X25519:
;     x25519_clamp_scalar, x25519_scalarmult, x25519_keygen,
;     x25519_is_low_order, x25519_scalarmult_checked
;   SHA-512:
;     kex_sha512_init, kex_sha512_compress, kex_sha512_update,
;     kex_sha512_final, kex_sha512_hash, kex_sha512_zeroize
;   Scalar Arithmetic (sc25519):
;     sc_reduce, sc_muladd, sc_is_canonical
;   Edwards & Ed25519:
;     ge_p3_0, ge_p2_0, ge_p3_to_p2, ge_p3_to_cached, ge_p1p1_to_p2,
;     ge_p1p1_to_p3, ge_p2_dbl, ge_p3_dbl, ge_add, ge_sub, ge_p3_tobytes,
;     ge_tobytes, ge_frombytes_negate_vartime, ge_scalarmult_base,
;     ge_double_scalarmult_vartime, ed25519_keygen, ed25519_sign,
;     ed25519_verify
;
; Register & ABI Contract:
;   - All functions use SysV AMD64 internal arguments: rdi, rsi, rdx, rcx, r8, r9.
;   - Return status in rax (AEGIS_OK = 0 on success, < 0 on error).
;   - Callee-saved registers rbx, rbp, r12..r15 are preserved via FN_PROLOGUE/
;     FN_EPILOGUE; no XMM6..XMM15 registers are modified.
;   - All secret-bearing stack buffers are zeroized before return.
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"
%include "crypto_kex.inc"

extern aegis_consttime_eq
extern x25519_keygen
extern x25519_scalarmult
extern ed25519_keygen
extern ed25519_sign
extern ed25519_verify

section .rodata
_ck_name_str:       db "crypto_kex", 0
_ck_version_str:    db "1.0.0-aegisws", 0

; RFC 7748 §6.1 Alice private -> public KAT
_kat_x25519_priv:
    db 0x77, 0x07, 0x6d, 0x0a, 0x73, 0x18, 0xa5, 0x7d
    db 0x3c, 0x16, 0xc1, 0x72, 0x51, 0xb2, 0x66, 0x45
    db 0xdf, 0x4c, 0x2f, 0x87, 0xeb, 0xc0, 0x99, 0x2a
    db 0xb1, 0x77, 0xfb, 0xa5, 0x1d, 0xb9, 0x2c, 0x2a

_kat_x25519_pub:
    db 0x85, 0x20, 0xf0, 0x09, 0x89, 0x30, 0xa7, 0x54
    db 0x74, 0x8b, 0x7d, 0xdc, 0xb4, 0x3e, 0xf7, 0x5a
    db 0x0d, 0xbf, 0x3a, 0x0d, 0x26, 0x38, 0x1a, 0xf4
    db 0xeb, 0xa4, 0xa9, 0x8e, 0xaa, 0x9b, 0x4e, 0x6a

; RFC 8032 §7.1 Test Vector 1 (empty message)
_kat_ed25519_sk:
    db 0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60
    db 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4
    db 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19
    db 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60

_kat_ed25519_pk:
    db 0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7
    db 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07, 0x3a
    db 0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25
    db 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07, 0x51, 0x1a

_kat_ed25519_sig:
    db 0xe5, 0x56, 0x43, 0x00, 0xc3, 0x60, 0xac, 0x72
    db 0x90, 0x86, 0xe2, 0xcc, 0x80, 0x6e, 0x82, 0x8a
    db 0x84, 0x87, 0x7f, 0x1e, 0xb8, 0xe5, 0xd9, 0x74
    db 0xd8, 0x73, 0xe0, 0x65, 0x22, 0x49, 0x01, 0x55
    db 0x5f, 0xb8, 0x82, 0x15, 0x90, 0xa3, 0x3b, 0xac
    db 0xc6, 0x1e, 0x39, 0x70, 0x1c, 0xf9, 0xb4, 0x6b
    db 0xd2, 0x5b, 0xf5, 0xf0, 0x59, 0x5b, 0xbe, 0x24
    db 0x65, 0x51, 0x41, 0x43, 0x8e, 0x7a, 0x10, 0x0b

section .bss
    alignb 16
_ck_comp_info:      resb AEGIS_COMPONENT_INFO_SIZE
_ck_static_vtable:  resb AEGIS_KEX_VTABLE_SIZE
_ck_info_init:      resq 1
_ck_vtable_init:    resq 1

section .text
global crypto_kex_component_info
global crypto_kex_fill_vtable
global crypto_kex_get_vtable
global crypto_kex_self_test

; ============================================================================
; crypto_kex_component_info() -> rax = aegis_component_info*
; ----------------------------------------------------------------------------
; Purpose:   Returns pointer to static module metadata struct.
; Inputs:    None
; Return:    rax = pointer to static aegis_component_info (never NULL)
; Clobbers:  rax, rcx
; Stack:     FN_PROLOGUE 0
; ============================================================================
crypto_kex_component_info:
    FN_PROLOGUE 0
    mov rax, [rel _ck_info_init]
    test rax, rax
    jnz .ready

    lea rax, [rel _ck_name_str]
    mov [rel _ck_comp_info + aegis_component_info.name_ptr], rax
    lea rax, [rel _ck_version_str]
    mov [rel _ck_comp_info + aegis_component_info.version_ptr], rax
    mov qword [rel _ck_comp_info + aegis_component_info.loc_hint], 3800
    mov qword [rel _ck_comp_info + aegis_component_info.flags], 1
    mov qword [rel _ck_info_init], 1

.ready:
    lea rax, [rel _ck_comp_info]
    FN_EPILOGUE 0

; ============================================================================
; crypto_kex_fill_vtable(rdi=vt) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Populates caller-provided aegis_kex_vtable with function ptrs.
; Inputs:    rdi = aegis_kex_vtable* vt
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx
; Stack:     Leaf (0 bytes)
; ============================================================================
crypto_kex_fill_vtable:
    test rdi, rdi
    jz .err

    lea rax, [rel x25519_keygen]
    mov [rdi + aegis_kex_vtable.x25519_keygen], rax
    lea rax, [rel x25519_scalarmult]
    mov [rdi + aegis_kex_vtable.x25519_scalarmult], rax
    lea rax, [rel ed25519_sign]
    mov [rdi + aegis_kex_vtable.ed25519_sign], rax
    lea rax, [rel ed25519_verify]
    mov [rdi + aegis_kex_vtable.ed25519_verify], rax

    xor eax, eax
    ret
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; crypto_kex_get_vtable() -> rax = aegis_kex_vtable*
; ----------------------------------------------------------------------------
; Purpose:   Returns pointer to lazily initialized static aegis_kex_vtable.
; Inputs:    None
; Return:    rax = const aegis_kex_vtable*
; Clobbers:  rax, rdi
; Stack:     FN_PROLOGUE 0
; ============================================================================
crypto_kex_get_vtable:
    FN_PROLOGUE 0
    mov rax, [rel _ck_vtable_init]
    test rax, rax
    jnz .ready
    lea rdi, [rel _ck_static_vtable]
    call crypto_kex_fill_vtable
    mov qword [rel _ck_vtable_init], 1
.ready:
    lea rax, [rel _ck_static_vtable]
    FN_EPILOGUE 0

; ============================================================================
; crypto_kex_self_test() -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Executes built-in RFC 7748 X25519 and RFC 8032 Ed25519 KATs.
; Inputs:    None
; Return:    rax = AEGIS_OK (0) on pass, AEGIS_ERR_PROTOCOL (-7) on failure
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 128
;   [rbp +  0 .. 31] : pub32 (32B)
;   [rbp + 32 .. 95] : sig64 (64B)
; ============================================================================
crypto_kex_self_test:
    FN_PROLOGUE 128

    ; 1. X25519 keygen KAT
    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_x25519_priv]
    call x25519_keygen
    test rax, rax
    jnz .fail

    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_x25519_pub]
    mov rdx, 32
    call aegis_consttime_eq
    cmp rax, 1
    jne .fail

    ; 2. Ed25519 keygen KAT
    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_ed25519_sk]
    call ed25519_keygen
    test rax, rax
    jnz .fail

    lea rdi, [rbp + 0]
    lea rsi, [rel _kat_ed25519_pk]
    mov rdx, 32
    call aegis_consttime_eq
    cmp rax, 1
    jne .fail

    ; 3. Ed25519 sign KAT (empty msg)
    lea rdi, [rbp + 32]
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _kat_ed25519_sk]
    lea r8,  [rbp + 0]
    call ed25519_sign
    test rax, rax
    jnz .fail

    lea rdi, [rbp + 32]
    lea rsi, [rel _kat_ed25519_sig]
    mov rdx, 64
    call aegis_consttime_eq
    cmp rax, 1
    jne .fail

    ; 4. Ed25519 verify KAT
    lea rdi, [rbp + 32]
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _kat_ed25519_pk]
    call ed25519_verify
    test rax, rax
    jnz .fail

    xor eax, eax
    FN_EPILOGUE 128

.fail:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 128
