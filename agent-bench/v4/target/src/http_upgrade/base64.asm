; ============================================================================
; http_upgrade/base64.asm — Strict Base64, SHA-1 Fallback & Accept Key
; ============================================================================
; Implements:
;   - http_base64_encode
;   - http_base64_decode_strict
;   - http_sha1_init
;   - http_sha1_update
;   - http_sha1_final
;   - http_sha1_fallback
;   - ws_compute_accept_key
;   - ws_compute_accept_key_vtable
; ============================================================================
default rel

%include "http_upgrade.inc"

section .rodata
_b64_enc_table:
    db "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"

; 256-byte strict Base64 decode table:
;   0..63 = valid 6-bit value
;   0xFE  = '=' padding character
;   0xFF  = invalid character
align 16
_b64_dec_table:
    ; 0x00..0x1F
    times 32 db 0xFF
    ; 0x20..0x2F: SP ! " # $ % & ' ( ) * + , - . /
    db 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
    db 0xFF, 0xFF, 0xFF, 62,   0xFF, 0xFF, 0xFF, 63
    ; 0x30..0x3F: 0-9 : ; < = > ?
    db 52, 53, 54, 55, 56, 57, 58, 59, 60, 61
    db 0xFF, 0xFF, 0xFF, 0xFE, 0xFF, 0xFF
    ; 0x40..0x4F: @ A-O
    db 0xFF, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14
    ; 0x50..0x5F: P-Z [ \ ] ^ _
    db 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25
    db 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
    ; 0x60..0x6F: ` a-o
    db 0xFF, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40
    ; 0x70..0x7F: p-z { | } ~ DEL
    db 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51
    db 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
    ; 0x80..0xFF
    times 128 db 0xFF

; RFC 6455 §1.3 WebSocket GUID (36 bytes)
_ws_guid:
    db "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

section .text
global http_base64_encode
global http_base64_decode_strict
global http_sha1_init
global http_sha1_update
global http_sha1_final
global http_sha1_fallback
global ws_compute_accept_key
global ws_compute_accept_key_vtable

; ============================================================================
; http_base64_encode(rdi=src, rsi=src_len, rdx=dst, rcx=dst_cap) -> rax
; ----------------------------------------------------------------------------
; Purpose : Standard RFC 4648 Base64 encoding with '=' padding.
; Inputs  : rdi = src ptr, rsi = src_len, rdx = dst ptr, rcx = dst_cap.
; Return  : rax = encoded length (>= 0) or negative error (INVAL / NOMEM).
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_base64_encode:
    FN_PROLOGUE 0
    test rdx, rdx
    jz .inval
    test rsi, rsi
    jz .empty
    test rdi, rdi
    jz .inval

    ; Required output length = ((src_len + 2) / 3) * 4
    lea rax, [rsi + 2]
    mov r8, 3
    mov r9, rdx                 ; save dst
    xor rdx, rdx
    div r8
    shl rax, 2                  ; out_len
    cmp rcx, rax
    jb .nomem

    mov r12, rax                ; save total out_len
    mov rdx, r9                 ; dst
    lea r10, [rel _b64_enc_table]

.loop3:
    cmp rsi, 3
    jb .tail
    movzx eax, byte [rdi]
    movzx r8d, byte [rdi + 1]
    movzx r9d, byte [rdi + 2]
    shl eax, 16
    shl r8d, 8
    or eax, r8d
    or eax, r9d

    mov ecx, eax
    shr ecx, 18
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx], cl

    mov ecx, eax
    shr ecx, 12
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx + 1], cl

    mov ecx, eax
    shr ecx, 6
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx + 2], cl

    and eax, 0x3F
    mov cl, [r10 + rax]
    mov [rdx + 3], cl

    add rdi, 3
    add rdx, 4
    sub rsi, 3
    jmp .loop3

.tail:
    test rsi, rsi
    jz .done
    cmp rsi, 1
    je .tail1

    ; 2 bytes remaining
    movzx eax, byte [rdi]
    movzx r8d, byte [rdi + 1]
    shl eax, 16
    shl r8d, 8
    or eax, r8d

    mov ecx, eax
    shr ecx, 18
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx], cl

    mov ecx, eax
    shr ecx, 12
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx + 1], cl

    mov ecx, eax
    shr ecx, 6
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx + 2], cl

    mov byte [rdx + 3], '='
    jmp .done

.tail1:
    movzx eax, byte [rdi]
    shl eax, 16

    mov ecx, eax
    shr ecx, 18
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx], cl

    mov ecx, eax
    shr ecx, 12
    and ecx, 0x3F
    mov cl, [r10 + rcx]
    mov [rdx + 1], cl

    mov byte [rdx + 2], '='
    mov byte [rdx + 3], '='

.done:
    mov rax, r12
    FN_EPILOGUE 0
.empty:
    xor rax, rax
    FN_EPILOGUE 0
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_base64_decode_strict(rdi=src, rsi=src_len, rdx=dst, rcx=dst_cap) -> rax
; ----------------------------------------------------------------------------
; Purpose : Strict RFC 4648 Base64 decoder. Rejects non-alphabet bytes,
;           misplaced '=' padding, length % 4 != 0, and non-zero trailing bits.
; Inputs  : rdi = src ptr, rsi = src_len, rdx = dst ptr, rcx = dst_cap.
; Return  : rax = decoded byte count (>= 0), or AEGIS_ERR_PROTOCOL / NOMEM.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_base64_decode_strict:
    FN_PROLOGUE 0
    test rsi, rsi
    jz .empty
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    ; Length must be a multiple of 4
    test rsi, 3
    jnz .proto

    mov r12, rdi                ; src
    mov r13, rsi                ; src_len
    mov r14, rdx                ; dst
    mov r15, rcx                ; dst_cap

    ; Determine padding count (0, 1, or 2) from final 2 bytes
    xor rbx, rbx                ; pad = 0
    cmp byte [r12 + r13 - 1], '='
    jne .pad_known
    inc rbx
    cmp byte [r12 + r13 - 2], '='
    jne .pad_known
    inc rbx
.pad_known:
    mov rax, r13
    shr rax, 2                  ; num_quartets
    imul rax, rax, 3
    sub rax, rbx                ; out_len
    cmp r15, rax
    jb .nomem

    mov r15, rax                ; save out_len
    lea r10, [rel _b64_dec_table]
    mov r8, r13
    shr r8, 2                   ; remaining quartets

.q_loop:
    cmp r8, 1
    je .last_quartet

    movzx eax, byte [r12]
    movzx eax, byte [r10 + rax]
    cmp eax, 63
    ja .proto

    movzx ecx, byte [r12 + 1]
    movzx ecx, byte [r10 + rcx]
    cmp ecx, 63
    ja .proto

    movzx edx, byte [r12 + 2]
    movzx edx, byte [r10 + rdx]
    cmp edx, 63
    ja .proto

    movzx r9d, byte [r12 + 3]
    movzx r9d, byte [r10 + r9]
    cmp r9d, 63
    ja .proto

    shl eax, 18
    shl ecx, 12
    shl edx, 6
    or eax, ecx
    or eax, edx
    or eax, r9d

    mov r11d, eax
    shr r11d, 16
    mov [r14], r11b
    mov r11d, eax
    shr r11d, 8
    mov [r14 + 1], r11b
    mov [r14 + 2], al

    add r12, 4
    add r14, 3
    dec r8
    jmp .q_loop

.last_quartet:
    movzx eax, byte [r12]
    movzx eax, byte [r10 + rax]
    cmp eax, 63
    ja .proto

    movzx ecx, byte [r12 + 1]
    movzx ecx, byte [r10 + rcx]
    cmp ecx, 63
    ja .proto

    cmp rbx, 2
    je .pad2
    cmp rbx, 1
    je .pad1

    ; pad == 0
    movzx edx, byte [r12 + 2]
    movzx edx, byte [r10 + rdx]
    cmp edx, 63
    ja .proto
    movzx r9d, byte [r12 + 3]
    movzx r9d, byte [r10 + r9]
    cmp r9d, 63
    ja .proto

    shl eax, 18
    shl ecx, 12
    shl edx, 6
    or eax, ecx
    or eax, edx
    or eax, r9d
    mov r11d, eax
    shr r11d, 16
    mov [r14], r11b
    mov r11d, eax
    shr r11d, 8
    mov [r14 + 1], r11b
    mov [r14 + 2], al
    jmp .done

.pad1:
    movzx edx, byte [r12 + 2]
    movzx edx, byte [r10 + rdx]
    cmp edx, 63
    ja .proto
    ; Enforce canonical zero trailing 2 bits
    test edx, 0x03
    jnz .proto

    shl eax, 18
    shl ecx, 12
    shl edx, 6
    or eax, ecx
    or eax, edx
    mov r11d, eax
    shr r11d, 16
    mov [r14], r11b
    mov r11d, eax
    shr r11d, 8
    mov [r14 + 1], r11b
    jmp .done

.pad2:
    ; Enforce canonical zero trailing 4 bits in 2nd char
    test ecx, 0x0F
    jnz .proto

    shl eax, 18
    shl ecx, 12
    or eax, ecx
    shr eax, 16
    mov [r14], al

.done:
    mov rax, r15
    FN_EPILOGUE 0
.empty:
    xor rax, rax
    FN_EPILOGUE 0
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; _sha1_compress(rdi=u32 state[5], rsi=const u8 block[64])
; Internal FIPS 180-4 SHA-1 single-block compression function.
; Stack: FN_PROLOGUE 336 (W[80] = 320B at [rbp+0..319], state* at [rbp+320]).
; ============================================================================
_sha1_compress:
    FN_PROLOGUE 336
    mov [rbp + 320], rdi        ; save state*

    ; Load 16 big-endian 32-bit words into W[0..15]
    xor rcx, rcx
.load_w:
    mov eax, [rsi + rcx * 4]
    bswap eax
    mov [rbp + rcx * 4], eax
    inc rcx
    cmp rcx, 16
    jb .load_w

    ; Expand W[16..79]
.expand_w:
    mov eax, [rbp + rcx * 4 - 12]   ; W[t-3]
    xor eax, [rbp + rcx * 4 - 32]   ; W[t-8]
    xor eax, [rbp + rcx * 4 - 56]   ; W[t-14]
    xor eax, [rbp + rcx * 4 - 64]   ; W[t-16]
    rol eax, 1
    mov [rbp + rcx * 4], eax
    inc rcx
    cmp rcx, 80
    jb .expand_w

    ; Load a, b, c, d, e into r8d, r9d, r10d, r11d, r12d
    mov r8d,  [rdi + 0]
    mov r9d,  [rdi + 4]
    mov r10d, [rdi + 8]
    mov r11d, [rdi + 12]
    mov r12d, [rdi + 16]

    xor rcx, rcx
.round_loop:
    cmp rcx, 20
    jb .r0
    cmp rcx, 40
    jb .r1
    cmp rcx, 60
    jb .r2
    ; Rounds 60..79: f = b ^ c ^ d, k = 0xCA62C1D6
    mov eax, r9d
    xor eax, r10d
    xor eax, r11d
    mov edx, 0xCA62C1D6
    jmp .step

.r0:
    ; Rounds 0..19: f = (b & c) | ((~b) & d), k = 0x5A827999
    mov eax, r9d
    and eax, r10d
    mov edx, r9d
    not edx
    and edx, r11d
    or eax, edx
    mov edx, 0x5A827999
    jmp .step

.r1:
    ; Rounds 20..39: f = b ^ c ^ d, k = 0x6ED9EBA1
    mov eax, r9d
    xor eax, r10d
    xor eax, r11d
    mov edx, 0x6ED9EBA1
    jmp .step

.r2:
    ; Rounds 40..59: f = (b & c) | (b & d) | (c & d), k = 0x8F1BBCDC
    mov eax, r9d
    and eax, r10d
    mov r13d, r9d
    or r13d, r10d
    and r13d, r11d
    or eax, r13d
    mov edx, 0x8F1BBCDC

.step:
    ; temp = rol32(a, 5) + f + e + k + W[t]
    mov r13d, r8d
    rol r13d, 5
    add r13d, eax
    add r13d, r12d
    add r13d, edx
    add r13d, [rbp + rcx * 4]

    mov r12d, r11d              ; e = d
    mov r11d, r10d              ; d = c
    mov r10d, r9d
    rol r10d, 30                ; c = rol32(b, 30)
    mov r9d, r8d                ; b = a
    mov r8d, r13d               ; a = temp

    inc rcx
    cmp rcx, 80
    jb .round_loop

    mov rdi, [rbp + 320]
    add [rdi + 0],  r8d
    add [rdi + 4],  r9d
    add [rdi + 8],  r10d
    add [rdi + 12], r11d
    add [rdi + 16], r12d

    ; Zeroize W[80] on stack
    mov rdi, rbp
    mov rsi, 320
    call aegis_zeroize
    FN_EPILOGUE 336

; ============================================================================
; http_sha1_init(rdi=http_sha1_ctx* ctx) -> rax = AEGIS_OK or INVAL
; ----------------------------------------------------------------------------
; Purpose : Initialize self-contained SHA-1 fallback state (FIPS 180-4).
; Inputs  : rdi = http_sha1_ctx* ctx (96 bytes).
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_sha1_init:
    test rdi, rdi
    jz .inval
    mov dword [rdi + http_sha1_ctx.state + 0],  0x67452301
    mov dword [rdi + http_sha1_ctx.state + 4],  0xEFCDAB89
    mov dword [rdi + http_sha1_ctx.state + 8],  0x98BADCFE
    mov dword [rdi + http_sha1_ctx.state + 12], 0x10325476
    mov dword [rdi + http_sha1_ctx.state + 16], 0xC3D2E1F0
    mov dword [rdi + http_sha1_ctx.pad], 0
    mov qword [rdi + http_sha1_ctx.count], 0
    xor rax, rax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; http_sha1_update(rdi=ctx*, rsi=data, rdx=len) -> rax = AEGIS_OK or INVAL
; ----------------------------------------------------------------------------
; Purpose : Feed bytes into self-contained SHA-1 fallback context.
; Inputs  : rdi = http_sha1_ctx* ctx, rsi = data ptr, rdx = byte length.
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_sha1_update:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; ctx*
    mov r13, rsi                ; data*
    mov r14, rdx                ; len

    mov r15, [r12 + http_sha1_ctx.count]
    and r15, 63                 ; buf_used = count & 63
    add [r12 + http_sha1_ctx.count], r14

    ; If partial block exists in ctx.buf, try to fill it
    test r15, r15
    jz .full_blocks

    mov rbx, 64
    sub rbx, r15                ; space = 64 - buf_used
    cmp r14, rbx
    jb .copy_tail

    lea rdi, [r12 + http_sha1_ctx.buf + r15]
    mov rsi, r13
    mov rdx, rbx
    call aegis_memcpy

    lea rdi, [r12 + http_sha1_ctx.state]
    lea rsi, [r12 + http_sha1_ctx.buf]
    call _sha1_compress

    add r13, rbx
    sub r14, rbx

.full_blocks:
    cmp r14, 64
    jb .copy_tail
    lea rdi, [r12 + http_sha1_ctx.state]
    mov rsi, r13
    call _sha1_compress
    add r13, 64
    sub r14, 64
    jmp .full_blocks

.copy_tail:
    test r14, r14
    jz .ok
    mov r15, [r12 + http_sha1_ctx.count]
    sub r15, r14
    and r15, 63
    lea rdi, [r12 + http_sha1_ctx.buf + r15]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy

.ok:
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_sha1_final(rdi=ctx*, rsi=out20) -> rax = AEGIS_OK or INVAL
; ----------------------------------------------------------------------------
; Purpose : Finalize SHA-1 digest, write 20 bytes to out20, and zeroize ctx.
; Inputs  : rdi = http_sha1_ctx* ctx, rsi = uint8_t out20[20].
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_sha1_final:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; ctx*
    mov r13, rsi                ; out20*

    mov r14, [r12 + http_sha1_ctx.count]
    mov r15, r14
    shl r15, 3                  ; total bit length

    mov rbx, r14
    and rbx, 63                 ; buf_used
    mov byte [r12 + http_sha1_ctx.buf + rbx], 0x80
    inc rbx

    cmp rbx, 56
    jbe .pad_zeros

    ; Zero rest of current block and compress
    lea rdi, [r12 + http_sha1_ctx.buf + rbx]
    xor rsi, rsi
    mov rdx, 64
    sub rdx, rbx
    call aegis_memset

    lea rdi, [r12 + http_sha1_ctx.state]
    lea rsi, [r12 + http_sha1_ctx.buf]
    call _sha1_compress
    xor rbx, rbx

.pad_zeros:
    lea rdi, [r12 + http_sha1_ctx.buf + rbx]
    xor rsi, rsi
    mov rdx, 56
    sub rdx, rbx
    call aegis_memset

    ; Append big-endian 64-bit bit length
    bswap r15
    mov [r12 + http_sha1_ctx.buf + 56], r15

    lea rdi, [r12 + http_sha1_ctx.state]
    lea rsi, [r12 + http_sha1_ctx.buf]
    call _sha1_compress

    ; Emit 20-byte big-endian digest
    xor rcx, rcx
.emit_loop:
    mov eax, [r12 + http_sha1_ctx.state + rcx * 4]
    bswap eax
    mov [r13 + rcx * 4], eax
    inc rcx
    cmp rcx, 5
    jb .emit_loop

    mov rdi, r12
    mov rsi, HTTP_SHA1_CTX_SIZE
    call aegis_zeroize

    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_sha1_fallback(rdi=data, rsi=len, rdx=out20) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
; Purpose : One-shot SHA-1 hash matching aegis_hash_vtable.sha1_hash ABI.
; Inputs  : rdi = data ptr, rsi = byte len, rdx = uint8_t out20[20].
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 96 (http_sha1_ctx at [rbp+0..95]).
; ============================================================================
http_sha1_fallback:
    FN_PROLOGUE 96
    test rdx, rdx
    jz .inval
    test rsi, rsi
    jz .skip_null_data
    test rdi, rdi
    jz .inval
.skip_null_data:
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    mov rdi, rbp
    call http_sha1_init

    mov rdi, rbp
    mov rsi, r12
    mov rdx, r13
    call http_sha1_update

    mov rdi, rbp
    mov rsi, r14
    call http_sha1_final
    FN_EPILOGUE 96
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 96

; ============================================================================
; ws_compute_accept_key_vtable(rdi=key_ptr, rsi=key_len, rdx=out28, rcx=vt*)
; ----------------------------------------------------------------------------
; Purpose : Compute RFC 6455 §1.3 Sec-WebSocket-Accept = Base64(SHA1(key+GUID))
;           using aegis_hash_vtable* when provided, else http_sha1_fallback.
; Inputs  : rdi = Sec-WebSocket-Key ptr (may have OWS)
;           rsi = Sec-WebSocket-Key len
;           rdx = uint8_t out28[28]
;           rcx = aegis_hash_vtable* (or NULL for standalone fallback)
; Return  : rax = 28 (WS_ACCEPT_B64_LEN) on success, or negative error.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 96 (60B concat buf at [rbp+0..59], 20B digest at [rbp+64..83]).
; ============================================================================
ws_compute_accept_key_vtable:
    FN_PROLOGUE 96
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdx                ; out28*
    mov r13, rcx                ; vt*

    call http_trim_ows          ; rax = trimmed_ptr, rdx = trimmed_len
    cmp rdx, WS_KEY_B64_LEN
    jne .proto

    ; Copy 24-byte trimmed key + 36-byte GUID into [rbp+0..59]
    mov rdi, rbp
    mov rsi, rax
    mov rdx, WS_KEY_B64_LEN
    call aegis_memcpy

    lea rdi, [rbp + WS_KEY_B64_LEN]
    lea rsi, [rel _ws_guid]
    mov rdx, WS_GUID_LEN
    call aegis_memcpy

    ; Dispatch SHA-1 via vtable if present, else self-contained fallback
    mov rdi, rbp
    mov rsi, (WS_KEY_B64_LEN + WS_GUID_LEN)
    lea rdx, [rbp + 64]
    test r13, r13
    jz .use_fallback
    mov rax, [r13 + aegis_hash_vtable.sha1_hash]
    test rax, rax
    jz .use_fallback
    call rax
    jmp .sha_done
.use_fallback:
    call http_sha1_fallback
.sha_done:
    test rax, rax
    js .cleanup_err

    ; Base64-encode 20-byte digest -> 28 bytes in out28
    lea rdi, [rbp + 64]
    mov rsi, HTTP_SHA1_DIGEST_SIZE
    mov rdx, r12
    mov rcx, WS_ACCEPT_B64_LEN
    call http_base64_encode
    mov r14, rax

    mov rdi, rbp
    mov rsi, 96
    call aegis_zeroize
    mov rax, r14
    FN_EPILOGUE 96

.cleanup_err:
    mov r14, rax
    mov rdi, rbp
    mov rsi, 96
    call aegis_zeroize
    mov rax, r14
    FN_EPILOGUE 96

.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 96
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 96

; ============================================================================
; ws_compute_accept_key(rdi=key_ptr, rsi=key_len, rdx=out28) -> rax = 28 / err
; ----------------------------------------------------------------------------
; Purpose : Compute Sec-WebSocket-Accept using the standalone SHA-1 fallback.
; Inputs  : rdi = key_ptr, rsi = key_len, rdx = out28[28].
; Return  : rax = 28 (WS_ACCEPT_B64_LEN) or negative error.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : Tail-calls ws_compute_accept_key_vtable with vt = NULL.
; ============================================================================
ws_compute_accept_key:
    xor rcx, rcx
    jmp ws_compute_accept_key_vtable
