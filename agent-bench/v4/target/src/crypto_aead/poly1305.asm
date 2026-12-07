; ============================================================================
; src/crypto_aead/poly1305.asm — RFC 8439 Poly1305 & ChaCha20-Poly1305 AEAD
; ============================================================================
; Implements RFC 8439 Sections 2.5, 2.6, 2.7, and 2.8:
;   - poly1305_init              : Clamp r, precompute s1 = 5*(r1>>2), store pad
;   - poly1305_update            : Streaming 16-byte block accumulator
;   - poly1305_pad16             : Zero-pad to 16-byte boundary (RFC 8439 §2.8)
;   - poly1305_reduce_canonical  : Branchless constant-time reduction mod 2^130-5
;   - poly1305_final             : Process tail block, reduce, add pad, emit tag16
;   - poly1305_mac               : One-shot Poly1305 MAC computation
;   - poly1305_zeroize           : Zeroize aegis_poly_ctx
;   - chacha20_poly1305_seal     : RFC 8439 §2.8 AEAD authenticated encryption
;   - chacha20_poly1305_open     : RFC 8439 §2.8 AEAD authenticated decryption
;                                  with constant-time MAC check & PT zeroize
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

extern chacha20_block_sse2
extern chacha20_xor_stream

section .rodata
    align 16
_poly_zero16:
    times 16 db 0

section .text
global poly1305_init
global poly1305_update
global poly1305_pad16
global poly1305_reduce_canonical
global poly1305_final
global poly1305_mac
global poly1305_zeroize
global chacha20_poly1305_seal
global chacha20_poly1305_open

; ============================================================================
; _poly1305_blocks(rdi=ctx*, rsi=data, rdx=num_blocks, ecx=hibit)
; ----------------------------------------------------------------------------
; Internal helper: processes `num_blocks` 16-byte blocks from `data` into
; `ctx->h` using 3x64-bit limbs modulo 2^130 - 5.
; `hibit` is 1 for full 16-byte blocks, or 0 for the padded final block
; (where the 0x01 sentinel byte is already placed inside the 16-byte buffer).
; Clobbers: rax, rcx, rdx, rsi, r8..r11, r12..r15, rbx.
; ============================================================================
_poly1305_blocks:
    FN_PROLOGUE 0
    test rdx, rdx
    jz .done

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; data ptr
    mov r14, rdx                    ; block count
    mov r15d, ecx                   ; hibit (0 or 1)

    ; Load clamped r0, r1, s1 and running h0, h1, h2
    mov r8,  [r12 + aegis_poly_ctx.h + 0]
    mov r9,  [r12 + aegis_poly_ctx.h + 8]
    mov r10, [r12 + aegis_poly_ctx.h + 16]

.block_loop:
    ; h += m_i + (hibit << 128)
    add r8,  [r13 + 0]
    adc r9,  [r13 + 8]
    adc r10, r15

    ; Compute d0 = h0*r0 + h1*s1  (128-bit in rbx:rcx)
    mov rax, r8
    mul qword [r12 + aegis_poly_ctx.r + 0]      ; h0 * r0
    mov rcx, rax                                ; d0_lo
    mov rbx, rdx                                ; d0_hi

    mov rax, r9
    mul qword [r12 + aegis_poly_ctx.s1]         ; h1 * s1
    add rcx, rax
    adc rbx, rdx                                ; d0 = rbx:rcx

    ; Compute d1 = h0*r1 + h1*r0 + h2*s1 (128-bit in rsi:rdi)
    mov rax, r8
    mul qword [r12 + aegis_poly_ctx.r + 8]      ; h0 * r1
    mov rdi, rax
    mov rsi, rdx

    mov rax, r9
    mul qword [r12 + aegis_poly_ctx.r + 0]      ; h1 * r0
    add rdi, rax
    adc rsi, rdx

    mov rax, r10
    mul qword [r12 + aegis_poly_ctx.s1]         ; h2 * s1 (h2 <= 6, s1 < 2^62)
    add rdi, rax
    adc rsi, rdx                                ; d1 = rsi:rdi

    ; Compute d2 = h2*r0 (fits in 64 bits: h2 <= 6, r0 < 2^60 -> < 2^63)
    mov rax, r10
    mul qword [r12 + aegis_poly_ctx.r + 0]
    mov r11, rax                                ; d2 = r11

    ; Carry propagation:
    ;   h0 = d0_lo
    ;   d1 += d0_hi -> h1 = d1_lo
    ;   d2 += d1_hi -> h2 = d2
    mov r8, rcx
    add rdi, rbx
    adc rsi, 0
    mov r9, rdi
    add r11, rsi

    ; Partial reduction mod 2^130 - 5:
    ;   c = h2 >> 2; h2 &= 3; h += 5 * c
    mov rax, r11
    shr rax, 2
    and r11, 3
    lea rax, [rax + rax*4]          ; rax = 5 * (h2 >> 2)
    add r8, rax
    adc r9, 0
    adc r11, 0
    mov r10, r11

    add r13, POLY1305_BLOCK_LEN
    dec r14
    jnz .block_loop

    ; Store updated accumulator limbs
    mov [r12 + aegis_poly_ctx.h + 0], r8
    mov [r12 + aegis_poly_ctx.h + 8], r9
    mov [r12 + aegis_poly_ctx.h + 16], r10

.done:
    FN_EPILOGUE 0

; ============================================================================
; poly1305_init(rdi=ctx*, rsi=otk32*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Initialize aegis_poly_ctx with a 32-byte one-time key (r || s).
;             Clamps r per RFC 8439 §2.5 and precomputes s1 = 5 * (r1 >> 2).
; Inputs    : rdi = aegis_poly_ctx* ctx (128 bytes)
;             rsi = const uint8_t otk[32]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
poly1305_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi

    mov rdi, r12
    mov rsi, AEGIS_POLY_CTX_SIZE
    call aegis_zeroize

    ; Load and clamp r0, r1:
    ;   r[3],r[7],r[11],r[15] &= 0x0F; r[4],r[8],r[12] &= 0xFC
    mov rax, [r13 + 0]
    mov rcx, 0x0FFFFFFC0FFFFFFF
    and rax, rcx
    mov [r12 + aegis_poly_ctx.r + 0], rax

    mov rdx, [r13 + 8]
    mov rcx, 0x0FFFFFFC0FFFFFFC
    and rdx, rcx
    mov [r12 + aegis_poly_ctx.r + 8], rdx

    ; s1 = 5 * (r1 >> 2)
    shr rdx, 2
    lea rdx, [rdx + rdx*4]
    mov [r12 + aegis_poly_ctx.s1], rdx

    ; Load one-time pad s0, s1 (bytes 16..31)
    mov rax, [r13 + 16]
    mov [r12 + aegis_poly_ctx.pad + 0], rax
    mov rax, [r13 + 24]
    mov [r12 + aegis_poly_ctx.pad + 8], rax

    mov qword [r12 + aegis_poly_ctx.flags], AEAD_FLAG_INITIALIZED

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; poly1305_update(rdi=ctx*, rsi=data*, rdx=len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Feed `len` bytes into streaming Poly1305 MAC context.
; Inputs    : rdi = aegis_poly_ctx* ctx
;             rsi = const uint8_t* data (nullable iff len == 0)
;             rdx = size_t len
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
poly1305_update:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_poly_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    test rax, AEAD_FLAG_FINALIZED
    jnz .bad_state

    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; data
    mov r14, rdx                    ; len
    add [r12 + aegis_poly_ctx.total_len], r14

    ; Check if partial buffer has bytes
    mov rbx, [r12 + aegis_poly_ctx.buf_len]
    test rbx, rbx
    jz .full_blocks

    mov rax, POLY1305_BLOCK_LEN
    sub rax, rbx                    ; space in buf
    cmp r14, rax
    jb .buffer_only

    ; Fill partial buffer to 16 bytes and process it
    lea rdi, [r12 + aegis_poly_ctx.buf]
    add rdi, rbx
    mov rsi, r13
    mov rdx, rax
    mov r15, rax                    ; save copy len
    call aegis_memcpy

    add r13, r15
    sub r14, r15
    mov qword [r12 + aegis_poly_ctx.buf_len], 0

    mov rdi, r12
    lea rsi, [r12 + aegis_poly_ctx.buf]
    mov rdx, 1
    mov ecx, 1                      ; hibit = 1 (full 16B block)
    call _poly1305_blocks

.full_blocks:
    mov rdx, r14
    shr rdx, 4                      ; num_blocks = len / 16
    test rdx, rdx
    jz .tail_bytes

    mov r15, rdx
    shl r15, 4                      ; bytes consumed
    mov rdi, r12
    mov rsi, r13
    mov ecx, 1                      ; hibit = 1
    call _poly1305_blocks

    add r13, r15
    sub r14, r15

.tail_bytes:
    test r14, r14
    jz .ok
    mov rbx, [r12 + aegis_poly_ctx.buf_len]

.buffer_only:
    lea rdi, [r12 + aegis_poly_ctx.buf]
    add rdi, rbx
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    add [r12 + aegis_poly_ctx.buf_len], r14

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
; poly1305_pad16(rdi=ctx*, rsi=len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Feed (16 - (len % 16)) % 16 zero bytes into Poly1305 per
;             RFC 8439 §2.8 AEAD construction.
; Inputs    : rdi = aegis_poly_ctx* ctx
;             rsi = uint64_t len (length of AAD or ciphertext just hashed)
; Return    : rax = AEGIS_OK or error from poly1305_update.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : Leaf tail-call or minimal frame.
; ============================================================================
poly1305_pad16:
    and rsi, 15
    jz .nothing
    mov rdx, 16
    sub rdx, rsi                    ; pad_len in [1..15]
    lea rsi, [rel _poly_zero16]
    jmp poly1305_update
.nothing:
    xor eax, eax
    ret

; ============================================================================
; poly1305_reduce_canonical(rdi=h3_ptr*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Branchlessly and constant-time reduce a 3x64-bit limb state
;             h = h[0] + h[1]*2^64 + h[2]*2^128 modulo p = 2^130 - 5 so that
;             0 <= h < 2^130 - 5. Properly handles edge states [2^130-5..2^130-1]
;             as well as unreduced carry limb h[2] >= 4.
; Inputs    : rdi = uint64_t h[3] (in/out)
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, r8, r9, r10, r11.
; Stack     : Leaf function, no frame.
; ============================================================================
poly1305_reduce_canonical:
    test rdi, rdi
    jz .inval

    mov r8,  [rdi + 0]              ; h0
    mov r9,  [rdi + 8]              ; h1
    mov r10, [rdi + 16]             ; h2

    ; First fold any h2 >= 4 into h0..h2
    mov rax, r10
    shr rax, 2
    and r10, 3
    lea rax, [rax + rax*4]          ; 5 * (h2 >> 2)
    add r8, rax
    adc r9, 0
    adc r10, 0

    ; Compute g = h + 5
    mov rcx, r8
    mov rdx, r9
    mov r11, r10
    add rcx, 5
    adc rdx, 0
    adc r11, 0

    ; mask = -((g2 >> 2) != 0) : all-1s if h >= 2^130 - 5, else 0
    shr r11, 2
    and r11, 1
    neg r11                         ; r11 = mask (0 or -1)
    mov rax, r11
    not rax                         ; rax = ~mask

    ; Constant-time select: h = mask ? g : h
    and r8, rax
    and rcx, r11
    or  r8, rcx

    and r9, rax
    and rdx, r11
    or  r9, rdx

    and r10, rax                    ; if reduced, g2 & 3 == 0

    mov [rdi + 0],  r8
    mov [rdi + 8],  r9
    mov [rdi + 16], r10

    xor eax, eax
    ret

.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; poly1305_final(rdi=ctx*, rsi=tag16_out*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Finalize Poly1305 MAC: process any partial block with 0x01
;             padding, canonically reduce mod 2^130-5, add secret pad mod 2^128,
;             emit 16-byte tag, and zeroize sensitive state in ctx.
; Inputs    : rdi = aegis_poly_ctx* ctx
;             rsi = uint8_t tag16_out[16]
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
poly1305_final:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rax, [rdi + aegis_poly_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state
    test rax, AEAD_FLAG_FINALIZED
    jnz .bad_state

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; tag16_out*

    mov rbx, [r12 + aegis_poly_ctx.buf_len]
    test rbx, rbx
    jz .reduce

    ; Append 0x01 sentinel and zero-pad remainder of 16-byte buffer
    lea rdi, [r12 + aegis_poly_ctx.buf]
    mov byte [rdi + rbx], 1
    inc rbx
.zero_pad_loop:
    cmp rbx, POLY1305_BLOCK_LEN
    jae .hash_tail
    mov byte [rdi + rbx], 0
    inc rbx
    jmp .zero_pad_loop

.hash_tail:
    mov qword [r12 + aegis_poly_ctx.buf_len], 0
    mov rdi, r12
    lea rsi, [r12 + aegis_poly_ctx.buf]
    mov rdx, 1
    xor ecx, ecx                    ; hibit = 0 (sentinel 0x01 is in buffer)
    call _poly1305_blocks

.reduce:
    lea rdi, [r12 + aegis_poly_ctx.h]
    call poly1305_reduce_canonical

    ; tag = (h + pad) mod 2^128
    mov rax, [r12 + aegis_poly_ctx.h + 0]
    mov rdx, [r12 + aegis_poly_ctx.h + 8]
    add rax, [r12 + aegis_poly_ctx.pad + 0]
    adc rdx, [r12 + aegis_poly_ctx.pad + 8]
    mov [r13 + 0], rax
    mov [r13 + 8], rdx

    or qword [r12 + aegis_poly_ctx.flags], AEAD_FLAG_FINALIZED

    ; Scrub secret key material from ctx
    lea rdi, [r12 + aegis_poly_ctx.r]
    mov rsi, 80                     ; r(16) + s1(8) + h(24) + pad(16) + buf(16)
    call aegis_zeroize

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ============================================================================
; poly1305_mac(rdi=otk32*, rsi=data*, rdx=len, rcx=tag16_out*) -> status
; ----------------------------------------------------------------------------
; Purpose   : One-shot Poly1305 MAC over a single contiguous buffer.
; Inputs    : rdi = const uint8_t otk[32]
;             rsi = const uint8_t* data (nullable iff len == 0)
;             rdx = size_t len
;             rcx = uint8_t tag16_out[16]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 128 (aegis_poly_ctx on stack).
; ============================================================================
poly1305_mac:
    FN_PROLOGUE 128                 ; [rbp + 0..127] = aegis_poly_ctx
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    test rdx, rdx
    jz .args_ok
    test rsi, rsi
    jz .inval

.args_ok:
    mov r12, rsi                    ; data
    mov r13, rdx                    ; len
    mov r14, rcx                    ; tag16_out

    mov rsi, rdi                    ; otk32
    mov rdi, rbp
    call poly1305_init
    test rax, rax
    jnz .err_out

    mov rdi, rbp
    mov rsi, r12
    mov rdx, r13
    call poly1305_update
    test rax, rax
    jnz .err_out

    mov rdi, rbp
    mov rsi, r14
    call poly1305_final

.err_out:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, AEGIS_POLY_CTX_SIZE
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 128

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 128

; ============================================================================
; poly1305_zeroize(rdi=ctx*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Zeroize an aegis_poly_ctx struct.
; Inputs    : rdi = aegis_poly_ctx* ctx.
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; ============================================================================
poly1305_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_POLY_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; chacha20_poly1305_seal(rdi=key32, rsi=nonce12, rdx=aad, rcx=aad_len,
;                        r8=pt, r9=pt_len, [rsp+8]=ct_out, [rsp+16]=tag16_out)
; ----------------------------------------------------------------------------
; Purpose   : RFC 8439 §2.8 AEAD_CHACHA20_POLY1305 authenticated encryption.
; Inputs    : rdi = const uint8_t key[32]
;             rsi = const uint8_t nonce[12]
;             rdx = const uint8_t* aad (nullable iff aad_len == 0)
;             rcx = size_t aad_len
;             r8  = const uint8_t* pt (nullable iff pt_len == 0)
;             r9  = size_t pt_len
;             arg6 = uint8_t* ct_out (nullable iff pt_len == 0)
;             arg7 = uint8_t* tag16_out (16 bytes, non-NULL)
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_OVERFLOW.
; Stack     : FN_PROLOGUE 208 (128B poly_ctx + 64B otk_block + 16B len_pair).
;             arg6 at [rbp + 272], arg7 at [rbp + 280].
; ============================================================================
chacha20_poly1305_seal:
    FN_PROLOGUE 208
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rax, [rbp + 280]            ; tag16_out
    test rax, rax
    jz .inval

    test rcx, rcx
    jz .check_pt
    test rdx, rdx
    jz .inval
.check_pt:
    test r9, r9
    jz .args_ok
    test r8, r8
    jz .inval
    mov rax, [rbp + 272]            ; ct_out
    test rax, rax
    jz .inval

.args_ok:
    mov r12, rdi                    ; key32
    mov r13, rsi                    ; nonce12
    mov r14, rdx                    ; aad
    mov r15, rcx                    ; aad_len
    mov rbx, r8                     ; pt
    push r9                         ; [rsp + 8] after sub? Better store in [rbp + 192 + ...]
    pop rax                         ; wait: use [rbp + 192] for pt_len!
    mov [rbp + 192], r9             ; saved pt_len

    ; 1. Generate Poly1305 one-time key using block counter 0 -> [rbp + 128..191]
    mov rdi, r12
    xor esi, esi
    mov rdx, r13
    lea rcx, [rbp + 128]
    call chacha20_block_sse2
    test rax, rax
    jnz .fail_scrub

    ; 2. Encrypt plaintext with ChaCha20 starting at counter = 1
    mov rdi, r12
    mov esi, 1
    mov rdx, r13
    mov rcx, rbx                    ; pt
    mov r8, [rbp + 272]             ; ct_out
    mov r9, [rbp + 192]             ; pt_len
    call chacha20_xor_stream
    test rax, rax
    jnz .fail_scrub

    ; 3. Initialize Poly1305 with first 32 bytes of counter-0 block
    mov rdi, rbp                    ; poly_ctx at [rbp + 0..127]
    lea rsi, [rbp + 128]
    call poly1305_init
    test rax, rax
    jnz .fail_scrub

    ; 4. Feed AAD + pad16(aad_len)
    mov rdi, rbp
    mov rsi, r14
    mov rdx, r15
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    mov rdi, rbp
    mov rsi, r15
    call poly1305_pad16

    ; 5. Feed ciphertext + pad16(ct_len)
    mov rdi, rbp
    mov rsi, [rbp + 272]            ; ct_out
    mov rdx, [rbp + 192]            ; pt_len
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    mov rdi, rbp
    mov rsi, [rbp + 192]
    call poly1305_pad16

    ; 6. Feed 64-bit LE aad_len || 64-bit LE pt_len
    ; Store length pair at [rbp + 128..143] (otk_block is no longer needed)
    mov rax, [rbp + 192]            ; pt_len
    mov [rbp + 128], r15            ; aad_len (LE)
    mov [rbp + 136], rax            ; pt_len (LE)
    mov rdi, rbp
    lea rsi, [rbp + 128]
    mov rdx, 16
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    ; 7. Finalize tag16_out
    mov rdi, rbp
    mov rsi, [rbp + 280]            ; tag16_out
    call poly1305_final

.fail_scrub:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 208
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 208

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 208

; ============================================================================
; chacha20_poly1305_open(rdi=key32, rsi=nonce12, rdx=aad, rcx=aad_len,
;                        r8=ct, r9=ct_len, [rsp+8]=tag16, [rsp+16]=pt_out)
; ----------------------------------------------------------------------------
; Purpose   : RFC 8439 §2.8 AEAD_CHACHA20_POLY1305 authenticated decryption.
;             Verifies tag in constant time BEFORE returning plaintext; if MAC
;             verification fails, zeroizes `pt_out` and returns AEGIS_ERR_BAD_MAC.
; Inputs    : rdi = const uint8_t key[32]
;             rsi = const uint8_t nonce[12]
;             rdx = const uint8_t* aad (nullable iff aad_len == 0)
;             rcx = size_t aad_len
;             r8  = const uint8_t* ct (nullable iff ct_len == 0)
;             r9  = size_t ct_len
;             arg6 = const uint8_t* tag16 (16 bytes, non-NULL)
;             arg7 = uint8_t* pt_out (nullable iff ct_len == 0)
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, AEGIS_ERR_OVERFLOW, or
;                   AEGIS_ERR_BAD_MAC (-4).
; Stack     : FN_PROLOGUE 224 (128B poly_ctx + 64B otk + 16B computed_tag + 16B scratch).
;             arg6 at [rbp + 288], arg7 at [rbp + 296].
; ============================================================================
chacha20_poly1305_open:
    FN_PROLOGUE 224
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rax, [rbp + 288]            ; tag16
    test rax, rax
    jz .inval

    test rcx, rcx
    jz .check_ct
    test rdx, rdx
    jz .inval
.check_ct:
    test r9, r9
    jz .args_ok
    test r8, r8
    jz .inval
    mov rax, [rbp + 296]            ; pt_out
    test rax, rax
    jz .inval

.args_ok:
    mov r12, rdi                    ; key32
    mov r13, rsi                    ; nonce12
    mov r14, rdx                    ; aad
    mov r15, rcx                    ; aad_len
    mov rbx, r8                     ; ct
    mov [rbp + 208], r9             ; ct_len

    ; 1. Generate Poly1305 OTK at counter 0 -> [rbp + 128..191]
    mov rdi, r12
    xor esi, esi
    mov rdx, r13
    lea rcx, [rbp + 128]
    call chacha20_block_sse2
    test rax, rax
    jnz .fail_scrub

    ; 2. Compute expected Poly1305 tag over AAD || pad || CT || pad || lens
    mov rdi, rbp
    lea rsi, [rbp + 128]
    call poly1305_init
    test rax, rax
    jnz .fail_scrub

    mov rdi, rbp
    mov rsi, r14
    mov rdx, r15
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    mov rdi, rbp
    mov rsi, r15
    call poly1305_pad16

    mov rdi, rbp
    mov rsi, rbx                    ; ct
    mov rdx, [rbp + 208]            ; ct_len
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    mov rdi, rbp
    mov rsi, [rbp + 208]
    call poly1305_pad16

    mov rax, [rbp + 208]
    mov [rbp + 128], r15            ; aad_len (LE)
    mov [rbp + 136], rax            ; ct_len (LE)
    mov rdi, rbp
    lea rsi, [rbp + 128]
    mov rdx, 16
    call poly1305_update
    test rax, rax
    jnz .fail_scrub

    lea rsi, [rbp + 192]            ; computed tag16 at [rbp + 192..207]
    mov rdi, rbp
    call poly1305_final
    test rax, rax
    jnz .fail_scrub

    ; 3. Constant-time tag comparison BEFORE decrypting
    lea rdi, [rbp + 192]
    mov rsi, [rbp + 288]            ; caller tag16
    mov rdx, POLY1305_TAG_LEN
    call aegis_consttime_eq
    cmp rax, 1
    jne .bad_mac

    ; 4. Decrypt ciphertext with ChaCha20 starting at counter = 1
    mov rdi, r12
    mov esi, 1
    mov rdx, r13
    mov rcx, rbx                    ; ct
    mov r8, [rbp + 296]             ; pt_out
    mov r9, [rbp + 208]             ; ct_len
    call chacha20_xor_stream
    jmp .fail_scrub

.bad_mac:
    ; Zeroize pt_out on authentication failure
    mov rdi, [rbp + 296]
    mov rsi, [rbp + 208]
    test rdi, rdi
    jz .ret_bad_mac
    test rsi, rsi
    jz .ret_bad_mac
    call aegis_zeroize
.ret_bad_mac:
    mov rax, AEGIS_ERR_BAD_MAC

.fail_scrub:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 224
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 224

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 224
