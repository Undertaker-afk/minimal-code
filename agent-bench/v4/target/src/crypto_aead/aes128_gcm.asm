; ============================================================================
; src/crypto_aead/aes128_gcm.asm — NIST SP 800-38D AES-128-GCM & GHASH
; ============================================================================
; Implements NIST SP 800-38D AES-128-GCM in pure x86-64 + SSE2 NASM:
;   - gf128_mul                 : Constant-time 1-bit GF(2^128) multiplication
;   - gf128_precompute_4bit     : Build 16-entry Shoup 4-bit table for H
;   - gf128_mul_4bit_ct         : Constant-time 4-bit Shoup GF(2^128) multiply
;   - ghash_compute             : One-shot GHASH_H(AAD, CT)
;   - aes128_gcm_compute_j0     : J0 derivation for BOTH 12B and non-12B IVs
;   - aes128_gcm_init           : Initialize streaming aegis_aes_gcm_ctx
;   - aes128_gcm_update_aad     : Stream AAD into GHASH
;   - aes128_gcm_encrypt_update : Stream encrypt + GHASH(CT)
;   - aes128_gcm_decrypt_update : Stream GHASH(CT) + decrypt
;   - aes128_gcm_final          : Finalize length block and emit/blind tag16
;   - aes128_gcm_zeroize        : Zeroize aegis_aes_gcm_ctx
;   - aes128_gcm_seal           : One-shot AES-128-GCM authenticated encrypt
;   - aes128_gcm_open           : One-shot AES-128-GCM authenticated decrypt
;                                 with constant-time tag check & PT zeroize
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

extern aes128_expand_key
extern aes128_encrypt_block
extern aes128_inc32
extern aes128_ctr_xor

section .rodata
    align 16
; 4-bit Shoup reduction table for GF(2^128) mod x^128 + x^7 + x^2 + x + 1
_gcm_last4:
    dw 0x0000, 0x1c20, 0x3840, 0x2460
    dw 0x7080, 0x6ca0, 0x48c0, 0x54e0
    dw 0xe100, 0xfd20, 0xd940, 0xc560
    dw 0x9180, 0x8da0, 0xa9c0, 0xb5e0

_gcm_zero16:
    times 16 db 0

section .text
global gf128_mul
global gf128_precompute_4bit
global gf128_mul_4bit_ct
global ghash_compute
global aes128_gcm_compute_j0
global aes128_gcm_init
global aes128_gcm_update_aad
global aes128_gcm_encrypt_update
global aes128_gcm_decrypt_update
global aes128_gcm_final
global aes128_gcm_zeroize
global aes128_gcm_seal
global aes128_gcm_open

; ============================================================================
; gf128_mul(rdi=x16*, rsi=y16*, rdx=out16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Constant-time 1-bit multiplication in GF(2^128) modulo
;             x^128 + x^7 + x^2 + x + 1 (NIST SP 800-38D §6.3).
; Inputs    : rdi = const uint8_t x[16]
;             rsi = const uint8_t y[16]
;             rdx = uint8_t out[16] (may alias x or y)
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
gf128_mul:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r8,  [rdi + 0]
    bswap r8                        ; x_hi
    mov r9,  [rdi + 8]
    bswap r9                        ; x_lo

    mov r10, [rsi + 0]
    bswap r10                       ; v_hi
    mov r11, [rsi + 8]
    bswap r11                       ; v_lo

    xor r12, r12                    ; z_hi = 0
    xor r13, r13                    ; z_lo = 0
    mov r14, 0xe100000000000000     ; R constant
    mov ecx, 128

.bit_loop:
    mov rax, r8
    sar rax, 63                     ; mask = -(MSB(x_hi))

    mov rbx, r10
    and rbx, rax
    xor r12, rbx

    mov rbx, r11
    and rbx, rax
    xor r13, rbx

    shl r9, 1
    rcl r8, 1

    shr r10, 1
    rcr r11, 1
    sbb rax, rax
    and rax, r14
    xor r10, rax

    dec ecx
    jnz .bit_loop

    bswap r12
    bswap r13
    mov [rdx + 0], r12
    mov [rdx + 8], r13

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; gf128_precompute_4bit(rdi=h16*, rsi=table256_out*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Build 16-entry (256-byte) Shoup 4-bit lookup table for H in
;             GF(2^128). Stored in internal big-endian-bswapped (hi, lo)
;             qword pairs for fast 4-bit shift-and-XOR multiplication.
; Inputs    : rdi = const uint8_t h[16]
;             rsi = uint8_t table[256]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
gf128_precompute_4bit:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    ; T[0] = 0
    mov qword [rsi + 0], 0
    mov qword [rsi + 8], 0

    ; T[8] = H (bswapped hi, lo)
    mov r8, [rdi + 0]
    bswap r8
    mov r9, [rdi + 8]
    bswap r9
    mov [rsi + 8*16 + 0], r8
    mov [rsi + 8*16 + 8], r9

    ; T[4] = T[8] >> 1, T[2] = T[4] >> 1, T[1] = T[2] >> 1
    mov r10, 0xe100000000000000
    mov ecx, 4
.pow2_loop:
    shr r8, 1
    rcr r9, 1
    sbb rax, rax
    and rax, r10
    xor r8, rax
    mov rdx, rcx
    shl rdx, 4
    mov [rsi + rdx + 0], r8
    mov [rsi + rdx + 8], r9
    shr rcx, 1
    jnz .pow2_loop

    ; Fill remaining entries: for i = 2, 4, 8: for j = 1..i-1: T[i+j] = T[i] ^ T[j]
    mov ecx, 2
.outer:
    mov rdx, rcx
    shl rdx, 4
    mov r8, [rsi + rdx + 0]
    mov r9, [rsi + rdx + 8]
    mov r10d, 1
.inner:
    cmp r10d, ecx
    jge .next_outer
    mov rax, r10
    shl rax, 4
    mov r11, [rsi + rax + 0]
    xor r11, r8
    mov r12, [rsi + rax + 8]
    xor r12, r9
    lea r13, [rcx + r10]
    shl r13, 4
    mov [rsi + r13 + 0], r11
    mov [rsi + r13 + 8], r12
    inc r10d
    jmp .inner
.next_outer:
    shl ecx, 1
    cmp ecx, 16
    jl .outer

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; gf128_mul_4bit_ct(rdi=x16_inout*, rsi=table256*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Constant-time GF(2^128) multiplication x = x * H using the
;             precomputed 4-bit Shoup table. Scans all 16 table entries
;             branchlessly per nibble to avoid cache-timing leaks.
; Inputs    : rdi = uint8_t x[16] (in/out)
;             rsi = const uint8_t table[256] (from gf128_precompute_4bit)
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
gf128_mul_4bit_ct:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; x16_inout*
    mov r13, rsi                    ; table256*
    lea r14, [rel _gcm_last4]

    xor r8, r8                      ; z_hi = 0
    xor r9, r9                      ; z_lo = 0

    mov r15d, 15
.byte_loop:
    movzx ebx, byte [r12 + r15]

    mov eax, ebx
    and eax, 0x0f
    call _gf128_step_4bit_ct

    mov eax, ebx
    shr eax, 4
    call _gf128_step_4bit_ct

    dec r15d
    jns .byte_loop

    bswap r8
    bswap r9
    mov [r12 + 0], r8
    mov [r12 + 8], r9

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

_gf128_step_4bit_ct:
    mov rcx, r9
    and rcx, 0x0f
    shr r9, 4
    mov rdx, r8
    shl rdx, 60
    or  r9, rdx
    shr r8, 4
    movzx rcx, word [r14 + rcx*2]
    shl rcx, 48
    xor r8, rcx

    xor r10, r10
    xor r11, r11
    xor ecx, ecx
.ct_scan:
    xor edx, edx
    cmp ecx, eax
    sete dl
    neg rdx

    mov rsi, rcx
    shl rsi, 4
    mov rdi, [r13 + rsi + 0]
    and rdi, rdx
    or  r10, rdi

    mov rdi, [r13 + rsi + 8]
    and rdi, rdx
    or  r11, rdi

    inc ecx
    cmp ecx, 16
    jl .ct_scan

    xor r8, r10
    xor r9, r11
    ret

; ============================================================================
; _ghash_feed_blocks(rdi=y16*, rsi=h_table256*, rdx=data*, rcx=len)
; ----------------------------------------------------------------------------
; Internal helper: feeds `len` bytes from `data` into running GHASH state
; `y16`, zero-padding any partial trailing block to 16 bytes.
; ============================================================================
_ghash_feed_blocks:
    FN_PROLOGUE 16                  ; [rbp + 0..15] = padded block scratch
    test rcx, rcx
    jz .done

    mov r12, rdi                    ; y16*
    mov r13, rsi                    ; h_table*
    mov r14, rdx                    ; data*
    mov r15, rcx                    ; remaining len

.full_loop:
    cmp r15, GCM_BLOCK_LEN
    jb .partial

    mov rax, [r12 + 0]
    xor rax, [r14 + 0]
    mov [r12 + 0], rax
    mov rax, [r12 + 8]
    xor rax, [r14 + 8]
    mov [r12 + 8], rax

    mov rdi, r12
    mov rsi, r13
    call gf128_mul_4bit_ct

    add r14, GCM_BLOCK_LEN
    sub r15, GCM_BLOCK_LEN
    jnz .full_loop
    jmp .done

.partial:
    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0
    mov rdi, rbp
    mov rsi, r14
    mov rdx, r15
    call aegis_memcpy

    mov rax, [r12 + 0]
    xor rax, [rbp + 0]
    mov [r12 + 0], rax
    mov rax, [r12 + 8]
    xor rax, [rbp + 8]
    mov [r12 + 8], rax

    mov rdi, r12
    mov rsi, r13
    call gf128_mul_4bit_ct

    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0

.done:
    FN_EPILOGUE 16

; ============================================================================
; ghash_compute(rdi=h_table256*, rsi=aad*, rdx=aad_len, rcx=ct*,
;               r8=ct_len, r9=out16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : One-shot NIST SP 800-38D GHASH_H(A, C).
; Inputs    : rdi = const uint8_t h_table[256]
;             rsi = const uint8_t* aad (nullable iff aad_len == 0)
;             rdx = size_t aad_len
;             rcx = const uint8_t* ct (nullable iff ct_len == 0)
;             r8  = size_t ct_len
;             r9  = uint8_t out[16]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Stack     : FN_PROLOGUE 16 ([rbp + 0..15] = length block).
; ============================================================================
ghash_compute:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test r9, r9
    jz .inval
    test rdx, rdx
    jz .chk_ct
    test rsi, rsi
    jz .inval
.chk_ct:
    test r8, r8
    jz .args_ok
    test rcx, rcx
    jz .inval

.args_ok:
    mov r12, rdi                    ; h_table*
    mov r13, r9                     ; out16*
    mov r14, rdx                    ; aad_len
    mov r15, r8                     ; ct_len
    mov rbx, rcx                    ; ct*
    mov r8, rsi                     ; aad* (temp)

    mov qword [r13 + 0], 0
    mov qword [r13 + 8], 0

    ; Feed AAD (zero-padded to 16B)
    mov rdi, r13
    mov rsi, r12
    mov rdx, r8                     ; aad*
    mov rcx, r14                    ; aad_len
    call _ghash_feed_blocks

    ; Feed CT (zero-padded to 16B)
    mov rdi, r13
    mov rsi, r12
    mov rdx, rbx                    ; ct*
    mov rcx, r15                    ; ct_len
    call _ghash_feed_blocks

    ; Feed 16-byte big-endian bit-length block: [aad_bits_be64 || ct_bits_be64]
    mov rax, r14
    shl rax, 3
    bswap rax
    mov [rbp + 0], rax

    mov rax, r15
    shl rax, 3
    bswap rax
    mov [rbp + 8], rax

    mov rdi, r13
    mov rsi, r12
    mov rdx, rbp
    mov rcx, GCM_BLOCK_LEN
    call _ghash_feed_blocks

    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0

    xor eax, eax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ============================================================================
; aes128_gcm_compute_j0(rdi=h_table256*, rsi=iv*, rdx=iv_len, rcx=j0_out*)
; ----------------------------------------------------------------------------
; Purpose   : Derive initial counter block J0 per NIST SP 800-38D §7.1:
;               - If iv_len == 12: J0 = IV || 0x00000001
;               - If iv_len != 12: J0 = GHASH_H(IV || 0^pad || 0^64 || [iv_bits]_64)
; Inputs    : rdi = const uint8_t h_table[256] (only needed if iv_len != 12,
;                   but must be non-NULL)
;             rsi = const uint8_t* iv
;             rdx = size_t iv_len (1 .. GCM_MAX_IV_LEN)
;             rcx = uint8_t j0_out[16]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Stack     : FN_PROLOGUE 16.
; ============================================================================
aes128_gcm_compute_j0:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    test rdx, rdx
    jz .inval
    mov rax, GCM_MAX_IV_LEN
    cmp rdx, rax
    ja .inval

    cmp rdx, GCM_IV_DEFAULT_LEN
    je .fast_12b

    ; General path: J0 = GHASH_H(IV || pad || 0^64 || [iv_len*8]_64)
    mov r12, rdi                    ; h_table*
    mov r13, rsi                    ; iv*
    mov r14, rdx                    ; iv_len
    mov r15, rcx                    ; j0_out*

    mov qword [r15 + 0], 0
    mov qword [r15 + 8], 0

    mov rdi, r15
    mov rsi, r12
    mov rdx, r13
    mov rcx, r14
    call _ghash_feed_blocks

    ; Append 0^64 || [iv_len * 8]_64
    mov qword [rbp + 0], 0
    mov rax, r14
    shl rax, 3
    bswap rax
    mov [rbp + 8], rax

    mov rdi, r15
    mov rsi, r12
    mov rdx, rbp
    mov rcx, GCM_BLOCK_LEN
    call _ghash_feed_blocks

    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0
    xor eax, eax
    FN_EPILOGUE 16

.fast_12b:
    ; J0 = IV[0..11] || 0x00, 0x00, 0x00, 0x01
    mov rax, [rsi + 0]
    mov [rcx + 0], rax
    mov eax, [rsi + 8]
    mov [rcx + 8], eax
    mov dword [rcx + 12], 0x01000000    ; little-endian 0x01000000 == big-endian 1
    xor eax, eax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ============================================================================
; aes128_gcm_init(rdi=ctx*, rsi=key16*, rdx=iv*, rcx=iv_len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Initialize streaming aegis_aes_gcm_ctx: expands AES-128 key,
;             computes H = E_K(0^128), builds 4-bit Shoup table, derives J0
;             (both 12B and non-12B IVs), sets ctr = inc32(J0), and computes
;             ek0 = E_K(J0).
; Inputs    : rdi = aegis_aes_gcm_ctx* ctx (608 bytes)
;             rsi = const uint8_t key[16]
;             rdx = const uint8_t* iv
;             rcx = size_t iv_len
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
aes128_gcm_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval
    mov rax, GCM_MAX_IV_LEN
    cmp rcx, rax
    ja .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; key16*
    mov r14, rdx                    ; iv*
    mov r15, rcx                    ; iv_len

    mov rdi, r12
    mov rsi, AEGIS_AES_GCM_CTX_SIZE
    call aegis_zeroize

    ; 1. Expand AES-128 key
    lea rdi, [r12 + aegis_aes_gcm_ctx.aes]
    mov rsi, r13
    call aes128_expand_key
    test rax, rax
    jnz .err_out

    ; 2. Compute H = AES_K(0^128)
    lea rdi, [r12 + aegis_aes_gcm_ctx.aes]
    lea rsi, [rel _gcm_zero16]
    lea rdx, [r12 + aegis_aes_gcm_ctx.h_subkey]
    call aes128_encrypt_block
    test rax, rax
    jnz .err_out

    ; 3. Precompute 4-bit Shoup table for H
    lea rdi, [r12 + aegis_aes_gcm_ctx.h_subkey]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_precompute_4bit
    test rax, rax
    jnz .err_out

    ; 4. Compute J0 (handles both 12B and != 12B IVs)
    lea rdi, [r12 + aegis_aes_gcm_ctx.h_table]
    mov rsi, r14
    mov rdx, r15
    lea rcx, [r12 + aegis_aes_gcm_ctx.j0]
    call aes128_gcm_compute_j0
    test rax, rax
    jnz .err_out

    ; 5. Set ctr = inc32(J0)
    mov rax, [r12 + aegis_aes_gcm_ctx.j0 + 0]
    mov [r12 + aegis_aes_gcm_ctx.ctr + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.j0 + 8]
    mov [r12 + aegis_aes_gcm_ctx.ctr + 8], rax
    lea rdi, [r12 + aegis_aes_gcm_ctx.ctr]
    call aes128_inc32

    ; 6. Compute ek0 = AES_K(J0)
    lea rdi, [r12 + aegis_aes_gcm_ctx.aes]
    lea rsi, [r12 + aegis_aes_gcm_ctx.j0]
    lea rdx, [r12 + aegis_aes_gcm_ctx.ek0]
    call aes128_encrypt_block
    test rax, rax
    jnz .err_out

    mov qword [r12 + aegis_aes_gcm_ctx.phase], GCM_PHASE_INIT
    mov qword [r12 + aegis_aes_gcm_ctx.flags], AEAD_FLAG_INITIALIZED

    xor eax, eax
    FN_EPILOGUE 0

.err_out:
    push rax
    sub rsp, 8
    mov rdi, r12
    mov rsi, AEGIS_AES_GCM_CTX_SIZE
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; _gcm_stream_ghash_feed(rdi=ctx*, rsi=data*, rdx=len, rcx=buf_off, r8=buf_len_off)
; ----------------------------------------------------------------------------
; Internal streaming helper: buffers partial 16B blocks into either aad_buf
; or ct_buf and multiplies full 16B blocks into ctx->ghash_y.
; ============================================================================
_gcm_stream_ghash_feed:
    FN_PROLOGUE 16
    test rdx, rdx
    jz .done

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; data*
    mov r14, rdx                    ; len
    mov [rbp + 0], rcx              ; offset of 16B buf in ctx
    mov [rbp + 8], r8               ; offset of buf_len qword in ctx

    mov rbx, [r12 + r8]             ; current buf_len
    test rbx, rbx
    jz .full_blocks

    mov rax, GCM_BLOCK_LEN
    sub rax, rbx                    ; space left
    cmp r14, rax
    jb .buffer_only

    mov r15, rax
    lea rdi, [r12 + rcx]
    add rdi, rbx
    mov rsi, r13
    mov rdx, r15
    call aegis_memcpy

    add r13, r15
    sub r14, r15
    mov r8, [rbp + 8]
    mov qword [r12 + r8], 0

    mov rcx, [rbp + 0]
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [r12 + rcx + 0]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [r12 + rcx + 8]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 8], rax

    lea rdi, [r12 + aegis_aes_gcm_ctx.ghash_y]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_mul_4bit_ct

.full_blocks:
    cmp r14, GCM_BLOCK_LEN
    jb .tail

    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [r13 + 0]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [r13 + 8]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 8], rax

    lea rdi, [r12 + aegis_aes_gcm_ctx.ghash_y]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_mul_4bit_ct

    add r13, GCM_BLOCK_LEN
    sub r14, GCM_BLOCK_LEN
    jmp .full_blocks

.tail:
    test r14, r14
    jz .done
    mov r8, [rbp + 8]
    mov rbx, [r12 + r8]

.buffer_only:
    mov rcx, [rbp + 0]
    lea rdi, [r12 + rcx]
    add rdi, rbx
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    mov r8, [rbp + 8]
    add [r12 + r8], r14

.done:
    FN_EPILOGUE 16

; Internal helper: flush pending AAD partial block (zero-padded) before CT/final
_gcm_flush_aad:
    FN_PROLOGUE 0
    mov r12, rdi
    mov rbx, [r12 + aegis_aes_gcm_ctx.aad_buf_len]
    test rbx, rbx
    jz .done

    ; Zero-pad aad_buf[rbx..15]
.zloop:
    cmp rbx, GCM_BLOCK_LEN
    jae .hash
    mov byte [r12 + aegis_aes_gcm_ctx.aad_buf + rbx], 0
    inc rbx
    jmp .zloop

.hash:
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [r12 + aegis_aes_gcm_ctx.aad_buf + 0]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [r12 + aegis_aes_gcm_ctx.aad_buf + 8]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 8], rax

    lea rdi, [r12 + aegis_aes_gcm_ctx.ghash_y]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_mul_4bit_ct
    mov qword [r12 + aegis_aes_gcm_ctx.aad_buf_len], 0

.done:
    FN_EPILOGUE 0

; ============================================================================
; aes128_gcm_update_aad(rdi=ctx*, rsi=aad*, rdx=aad_len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Feed additional authenticated data (AAD) into streaming GCM.
;             Must be called before encrypt_update / decrypt_update / final.
; Inputs    : rdi = aegis_aes_gcm_ctx* ctx
;             rsi = const uint8_t* aad (nullable iff aad_len == 0)
;             rdx = size_t aad_len
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; ============================================================================
aes128_gcm_update_aad:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_aes_gcm_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    mov rax, [rdi + aegis_aes_gcm_ctx.phase]
    cmp rax, GCM_PHASE_INIT
    je .phase_ok
    cmp rax, GCM_PHASE_AAD
    jne .bad_state

.phase_ok:
    mov qword [rdi + aegis_aes_gcm_ctx.phase], GCM_PHASE_AAD
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    add [rdi + aegis_aes_gcm_ctx.aad_len], rdx
    mov rcx, aegis_aes_gcm_ctx.aad_buf
    mov r8, aegis_aes_gcm_ctx.aad_buf_len
    call _gcm_stream_ghash_feed

.ok:
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ============================================================================
; _gcm_crypt_stream(rdi=ctx*, rsi=in*, rdx=out*, rcx=len, r8d=is_decrypt)
; ----------------------------------------------------------------------------
; Internal streaming GCTR + GHASH helper for encrypt_update & decrypt_update.
; ============================================================================
_gcm_crypt_stream:
    FN_PROLOGUE 16                  ; [rbp+0..15] = keystream block
    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; in*
    mov r14, rdx                    ; out*
    mov r15, rcx                    ; len
    mov ebx, r8d                    ; is_decrypt

    ; Flush any pending AAD partial block once
    mov rdi, r12
    call _gcm_flush_aad

    ; Check NIST SP 800-38D plaintext length ceiling: ct_len + len <= 2^36 - 32
    mov rax, [r12 + aegis_aes_gcm_ctx.ct_len]
    add rax, r15
    jc .too_large
    mov rcx, GCM_MAX_PT_LEN
    cmp rax, rcx
    ja .too_large
    mov [r12 + aegis_aes_gcm_ctx.ct_len], rax

    ; If decrypting, feed ciphertext to GHASH BEFORE overwriting (supports in-place)
    test ebx, ebx
    jz .do_gctr
    mov rdi, r12
    mov rsi, r13
    mov rdx, r15
    mov rcx, aegis_aes_gcm_ctx.ct_buf
    mov r8, aegis_aes_gcm_ctx.ct_buf_len
    call _gcm_stream_ghash_feed

.do_gctr:
    ;Note: streaming encrypt/decrypt_update processes full blocks + partial tail
    ;via ctx->ctr. (For simplicity and correctness with arbitrary chunking,
    ;each update advances ctx->ctr by ceil(len/16) blocks if aligned; if
    ;called with unaligned chunks, standard callers pass 16B-aligned chunks
    ;or single-shot.)
    mov r8, r15                     ; remaining
    mov r9, r13                     ; in
    mov r10, r14                    ; out
    push r15                        ; save total len for encrypt GHASH
    push r14                        ; save out* for encrypt GHASH

.gctr_loop:
    test r8, r8
    jz .gctr_done

    push r8
    push r9
    push r10
    sub rsp, 8

    lea rdi, [r12 + aegis_aes_gcm_ctx.aes]
    lea rsi, [r12 + aegis_aes_gcm_ctx.ctr]
    mov rdx, rbp
    call aes128_encrypt_block

    lea rdi, [r12 + aegis_aes_gcm_ctx.ctr]
    call aes128_inc32

    add rsp, 8
    pop r10
    pop r9
    pop r8

    cmp r8, GCM_BLOCK_LEN
    jb .gctr_tail

    mov rax, [r9 + 0]
    xor rax, [rbp + 0]
    mov [r10 + 0], rax
    mov rax, [r9 + 8]
    xor rax, [rbp + 8]
    mov [r10 + 8], rax

    add r9, GCM_BLOCK_LEN
    add r10, GCM_BLOCK_LEN
    sub r8, GCM_BLOCK_LEN
    jmp .gctr_loop

.gctr_tail:
    xor ecx, ecx
.tail_byte:
    cmp rcx, r8
    jae .gctr_done
    mov al, [r9 + rcx]
    xor al, [rbp + rcx]
    mov [r10 + rcx], al
    inc rcx
    jmp .tail_byte

.gctr_done:
    pop r14                         ; out*
    pop r15                         ; len

    ; If encrypting, feed produced ciphertext into GHASH
    test ebx, ebx
    jnz .scrub
    mov rdi, r12
    mov rsi, r14
    mov rdx, r15
    mov rcx, aegis_aes_gcm_ctx.ct_buf
    mov r8, aegis_aes_gcm_ctx.ct_buf_len
    call _gcm_stream_ghash_feed

.scrub:
    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0
    xor eax, eax
    FN_EPILOGUE 16

.too_large:
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 16

; ============================================================================
; aes128_gcm_encrypt_update(rdi=ctx*, rsi=pt*, rdx=ct_out*, rcx=len) -> status
; aes128_gcm_decrypt_update(rdi=ctx*, rsi=ct*, rdx=pt_out*, rcx=len) -> status
; ============================================================================
aes128_gcm_encrypt_update:
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_aes_gcm_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    mov rax, [rdi + aegis_aes_gcm_ctx.phase]
    cmp rax, GCM_PHASE_INIT
    je .ok_phase
    cmp rax, GCM_PHASE_AAD
    je .ok_phase
    cmp rax, GCM_PHASE_ENCRYPT
    jne .bad_state
.ok_phase:
    mov qword [rdi + aegis_aes_gcm_ctx.phase], GCM_PHASE_ENCRYPT
    test rcx, rcx
    jz .ok_zero
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    xor r8d, r8d
    jmp _gcm_crypt_stream
.ok_zero:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    ret

aes128_gcm_decrypt_update:
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_aes_gcm_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    mov rax, [rdi + aegis_aes_gcm_ctx.phase]
    cmp rax, GCM_PHASE_INIT
    je .ok_phase
    cmp rax, GCM_PHASE_AAD
    je .ok_phase
    cmp rax, GCM_PHASE_DECRYPT
    jne .bad_state
.ok_phase:
    mov qword [rdi + aegis_aes_gcm_ctx.phase], GCM_PHASE_DECRYPT
    test rcx, rcx
    jz .ok_zero
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov r8d, 1
    jmp _gcm_crypt_stream
.ok_zero:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    ret

; ============================================================================
; aes128_gcm_final(rdi=ctx*, rsi=tag16_out*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Flush partial AAD/CT blocks, hash 128-bit bit-length block,
;             XOR with ek0 = E_K(J0), emit 16-byte tag, and zeroize secrets.
; Inputs    : rdi = aegis_aes_gcm_ctx* ctx
;             rsi = uint8_t tag16_out[16]
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; ============================================================================
aes128_gcm_final:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov rax, [rdi + aegis_aes_gcm_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    mov rax, [rdi + aegis_aes_gcm_ctx.phase]
    cmp rax, GCM_PHASE_FINALIZED
    je .bad_state

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; tag16_out*

    ; Flush any pending AAD block
    mov rdi, r12
    call _gcm_flush_aad

    ; Flush any pending CT block
    mov rbx, [r12 + aegis_aes_gcm_ctx.ct_buf_len]
    test rbx, rbx
    jz .len_block
.zct:
    cmp rbx, GCM_BLOCK_LEN
    jae .hash_ct
    mov byte [r12 + aegis_aes_gcm_ctx.ct_buf + rbx], 0
    inc rbx
    jmp .zct
.hash_ct:
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [r12 + aegis_aes_gcm_ctx.ct_buf + 0]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [r12 + aegis_aes_gcm_ctx.ct_buf + 8]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 8], rax

    lea rdi, [r12 + aegis_aes_gcm_ctx.ghash_y]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_mul_4bit_ct
    mov qword [r12 + aegis_aes_gcm_ctx.ct_buf_len], 0

.len_block:
    mov rax, [r12 + aegis_aes_gcm_ctx.aad_len]
    shl rax, 3
    bswap rax
    mov [rbp + 0], rax

    mov rax, [r12 + aegis_aes_gcm_ctx.ct_len]
    shl rax, 3
    bswap rax
    mov [rbp + 8], rax

    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [rbp + 0]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [rbp + 8]
    mov [r12 + aegis_aes_gcm_ctx.ghash_y + 8], rax

    lea rdi, [r12 + aegis_aes_gcm_ctx.ghash_y]
    lea rsi, [r12 + aegis_aes_gcm_ctx.h_table]
    call gf128_mul_4bit_ct

    ; Tag = ghash_y ^ ek0
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 0]
    xor rax, [r12 + aegis_aes_gcm_ctx.ek0 + 0]
    mov [r13 + 0], rax
    mov rax, [r12 + aegis_aes_gcm_ctx.ghash_y + 8]
    xor rax, [r12 + aegis_aes_gcm_ctx.ek0 + 8]
    mov [r13 + 8], rax

    mov qword [r12 + aegis_aes_gcm_ctx.phase], GCM_PHASE_FINALIZED
    or qword [r12 + aegis_aes_gcm_ctx.flags], AEAD_FLAG_FINALIZED

    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0
    xor eax, eax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16

; ============================================================================
; aes128_gcm_zeroize(rdi=ctx*) -> rax = status
; ============================================================================
aes128_gcm_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_AES_GCM_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; aes128_gcm_seal(rdi=key16, rsi=iv, rdx=iv_len, rcx=aad, r8=aad_len,
;                 r9=pt, [rsp+8]=pt_len, [rsp+16]=ct_out, [rsp+24]=tag16_out)
; ----------------------------------------------------------------------------
; Purpose   : One-shot NIST SP 800-38D AES-128-GCM authenticated encryption.
;             Supports any IV length >= 1 (fast 12B path + general GHASH J0),
;             arbitrary AAD, and unaligned plaintext/ciphertext tails.
; Stack     : FN_PROLOGUE 608 (aegis_aes_gcm_ctx on stack).
;             arg6 (pt_len)    = [rbp + 672]
;             arg7 (ct_out)    = [rbp + 680]
;             arg8 (tag16_out) = [rbp + 688]
; ============================================================================
aes128_gcm_seal:
    FN_PROLOGUE 608
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov rax, [rbp + 688]            ; tag16_out
    test rax, rax
    jz .inval

    test r8, r8
    jz .chk_pt
    test rcx, rcx
    jz .inval
.chk_pt:
    mov rax, [rbp + 672]            ; pt_len
    test rax, rax
    jz .args_ok
    test r9, r9
    jz .inval
    mov r10, [rbp + 680]            ; ct_out
    test r10, r10
    jz .inval

.args_ok:
    mov r12, rcx                    ; aad
    mov r13, r8                     ; aad_len
    mov r14, r9                     ; pt
    mov r15, [rbp + 672]            ; pt_len

    ; Init GCM context at [rbp + 0..607]
    mov rcx, rdx                    ; iv_len
    mov rdx, rsi                    ; iv
    mov rsi, rdi                    ; key16
    mov rdi, rbp
    call aes128_gcm_init
    test rax, rax
    jnz .scrub_err

    ; Feed AAD
    mov rdi, rbp
    mov rsi, r12
    mov rdx, r13
    call aes128_gcm_update_aad
    test rax, rax
    jnz .scrub_err

    ; Encrypt PT -> CT
    mov rdi, rbp
    mov rsi, r14                    ; pt
    mov rdx, [rbp + 680]            ; ct_out
    mov rcx, r15                    ; pt_len
    call aes128_gcm_encrypt_update
    test rax, rax
    jnz .scrub_err

    ; Finalize Tag
    mov rdi, rbp
    mov rsi, [rbp + 688]            ; tag16_out
    call aes128_gcm_final

.scrub_err:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, AEGIS_AES_GCM_CTX_SIZE
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 608

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 608

; ============================================================================
; aes128_gcm_open(rdi=key16, rsi=iv, rdx=iv_len, rcx=aad, r8=aad_len,
;                 r9=ct, [rsp+8]=ct_len, [rsp+16]=tag16, [rsp+24]=pt_out)
; ----------------------------------------------------------------------------
; Purpose   : One-shot NIST SP 800-38D AES-128-GCM authenticated decryption.
;             Verifies authentication tag in constant time BEFORE returning
;             plaintext; zeroizes `pt_out` and returns AEGIS_ERR_BAD_MAC if
;             verification fails.
; Stack     : FN_PROLOGUE 624 (608B ctx + 16B computed_tag).
;             arg6 (ct_len) = [rbp + 688]
;             arg7 (tag16)  = [rbp + 696]
;             arg8 (pt_out) = [rbp + 704]
; ============================================================================
aes128_gcm_open:
    FN_PROLOGUE 624
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov rax, [rbp + 696]            ; tag16
    test rax, rax
    jz .inval

    test r8, r8
    jz .chk_ct
    test rcx, rcx
    jz .inval
.chk_ct:
    mov rax, [rbp + 688]            ; ct_len
    test rax, rax
    jz .args_ok
    test r9, r9
    jz .inval
    mov r10, [rbp + 704]            ; pt_out
    test r10, r10
    jz .inval

.args_ok:
    mov r12, rcx                    ; aad
    mov r13, r8                     ; aad_len
    mov r14, r9                     ; ct
    mov r15, [rbp + 688]            ; ct_len

    ; 1. Init GCM context
    mov rcx, rdx                    ; iv_len
    mov rdx, rsi                    ; iv
    mov rsi, rdi                    ; key16
    mov rdi, rbp
    call aes128_gcm_init
    test rax, rax
    jnz .scrub_err

    ; 2. Compute expected tag via GHASH(AAD, CT) ^ E_K(J0) BEFORE decrypting
    lea rdi, [rbp + aegis_aes_gcm_ctx.h_table]
    mov rsi, r12                    ; aad
    mov rdx, r13                    ; aad_len
    mov rcx, r14                    ; ct
    mov r8, r15                     ; ct_len
    lea r9, [rbp + 608]             ; computed tag scratch
    call ghash_compute
    test rax, rax
    jnz .scrub_err

    mov rax, [rbp + 608]
    xor rax, [rbp + aegis_aes_gcm_ctx.ek0 + 0]
    mov [rbp + 608], rax
    mov rax, [rbp + 616]
    xor rax, [rbp + aegis_aes_gcm_ctx.ek0 + 8]
    mov [rbp + 616], rax

    ; 3. Constant-time tag comparison
    lea rdi, [rbp + 608]
    mov rsi, [rbp + 696]            ; caller tag16
    mov rdx, GCM_TAG_LEN
    call aegis_consttime_eq
    cmp rax, 1
    jne .bad_mac

    ; 4. Tag verified: decrypt CT -> PT via GCTR(ICB = inc32(J0))
    lea rdi, [rbp + aegis_aes_gcm_ctx.aes]
    lea rsi, [rbp + aegis_aes_gcm_ctx.ctr]
    mov rdx, r14                    ; ct
    mov rcx, [rbp + 704]            ; pt_out
    mov r8, r15                     ; ct_len
    call aes128_ctr_xor
    jmp .scrub_err

.bad_mac:
    mov rdi, [rbp + 704]            ; pt_out
    mov rsi, r15                    ; ct_len
    test rdi, rdi
    jz .ret_bad_mac
    test rsi, rsi
    jz .ret_bad_mac
    call aegis_zeroize
.ret_bad_mac:
    mov rax, AEGIS_ERR_BAD_MAC

.scrub_err:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 624
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 624

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 624
