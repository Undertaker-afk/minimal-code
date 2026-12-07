; ============================================================================
; src/crypto_hash/digest_util.asm — Constant-time digest, hex & wipe utilities
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; Exports:
;   crypto_digest_eq   - Constant-time byte-slice equality (returns 1/0 or err)
;   crypto_hex_encode  - Lowercase hex encoder with optional NUL terminator
;   crypto_hex_decode  - Strict hex decoder (upper/lower) with wipe on error
;   crypto_wipe_stack  - Scrubs N bytes of stack below caller frame
;   crypto_zeroize     - Fence-protected memory zeroization
;   crypto_xor_bytes   - SSE2-accelerated bytewise XOR (dst = a ^ b)
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_UTIL
%include "crypto_hash.inc"

section .rodata
_hex_digits_lower: db "0123456789abcdef"

section .text
global crypto_digest_eq
global crypto_hex_encode
global crypto_hex_decode
global crypto_wipe_stack
global crypto_zeroize
global crypto_xor_bytes

; ============================================================================
; crypto_digest_eq(rdi = a, rsi = b, rdx = len) -> rax = 1 / 0 / err
; ----------------------------------------------------------------------------
; Purpose:   Constant-time comparison of two digest/MAC buffers.
;            Execution time and memory access pattern depend only on len,
;            never on the contents of a or b.
; Inputs:    rdi = pointer to buffer A
;            rsi = pointer to buffer B
;            rdx = length in bytes
; Return:    rax = 1 if equal (including len == 0),
;                  0 if different,
;                  AEGIS_ERR_INVAL (-1) if a == NULL or b == NULL (when len > 0)
; Clobbers:  rax, rcx, r8, r9 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_digest_eq:
    CH_PROLOGUE 0
    test rdx, rdx
    jz .len_zero

    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    ; Delegate to constant-time comparison or inline branchless XOR-OR loop.
    ; Using an inline branchless loop avoids any call overhead and guarantees
    ; zero secret-dependent branches.
    xor r8d, r8d                    ; r8d = accumulated XOR difference
    xor rcx, rcx                    ; rcx = byte index

    ; Process 8 bytes at a time when len >= 8
    mov r9, rdx
    and r9, ~7
    jz .tail_bytes

.qword_loop:
    mov rax, [rdi + rcx]
    xor rax, [rsi + rcx]
    mov r10, rax
    shr r10, 32
    or eax, r10d
    or r8d, eax
    add rcx, 8
    cmp rcx, r9
    jb .qword_loop

.tail_bytes:
    cmp rcx, rdx
    jae .finish

.byte_loop:
    movzx eax, byte [rdi + rcx]
    movzx r10d, byte [rsi + rcx]
    xor eax, r10d
    or r8d, eax
    inc rcx
    cmp rcx, rdx
    jb .byte_loop

.finish:
    xor eax, eax
    test r8d, r8d
    setz al
    CH_EPILOGUE 0

.len_zero:
    ; Even for len == 0, reject NULL pointers only if both NULL? No, 0 bytes
    ; of valid/empty slices are trivially equal if pointers are non-NULL or len==0.
    mov rax, 1
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; crypto_hex_encode(rdi = src, rsi = src_len, rdx = dst, rcx = dst_cap)
;   -> rax = bytes_written (2 * src_len) or negative error
; ----------------------------------------------------------------------------
; Purpose:   Encodes src[0..src_len-1] into lowercase hexadecimal ASCII in dst.
;            If dst_cap > 2 * src_len, writes a trailing NUL byte (not counted
;            in the returned byte count).
; Inputs:    rdi = src pointer (may be NULL if src_len == 0)
;            rsi = src_len in bytes
;            rdx = dst buffer pointer
;            rcx = dst_cap in bytes
; Return:    rax = 2 * src_len on success,
;                  AEGIS_ERR_INVAL (-1) on NULL pointer / length overflow,
;                  AEGIS_ERR_OVERFLOW (-5) if dst_cap < 2 * src_len
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hex_encode:
    CH_PROLOGUE 0
    test rdx, rdx
    jz .inval

    test rsi, rsi
    jz .empty_src

    test rdi, rdi
    jz .inval

    ; Check for 2 * src_len overflow (src_len > 0x7FFFFFFFFFFFFFFF)
    mov rax, rsi
    shr rax, 62
    jnz .overflow

    mov r8, rsi
    shl r8, 1                       ; r8 = required = 2 * src_len
    cmp rcx, r8
    jb .overflow

    lea r9, [rel _hex_digits_lower]
    xor r10, r10                    ; src index
    xor r11, r11                    ; dst index

.enc_loop:
    movzx eax, byte [rdi + r10]
    mov ebx, eax
    shr ebx, 4
    and eax, 0x0F
    mov bl, [r9 + rbx]
    mov al, [r9 + rax]
    mov [rdx + r11], bl
    mov [rdx + r11 + 1], al
    inc r10
    add r11, 2
    cmp r10, rsi
    jb .enc_loop

    ; Optional NUL terminator if dst_cap > 2 * src_len
    cmp rcx, r8
    jbe .done
    mov byte [rdx + r8], 0

.done:
    mov rax, r8
    CH_EPILOGUE 0

.empty_src:
    test rcx, rcx
    jz .empty_no_nul
    mov byte [rdx], 0
.empty_no_nul:
    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    CH_EPILOGUE 0

; ============================================================================
; _hex_nibble(al = ascii_char) -> eax = 0..15 or -1 if invalid
; ----------------------------------------------------------------------------
; Internal helper (no stack frame, preserves all registers except rax, r8).
; ============================================================================
_hex_nibble:
    cmp al, '0'
    jb .bad
    cmp al, '9'
    ja .try_lower
    sub al, '0'
    movzx eax, al
    ret
.try_lower:
    cmp al, 'a'
    jb .try_upper
    cmp al, 'f'
    ja .bad
    sub al, ('a' - 10)
    movzx eax, al
    ret
.try_upper:
    cmp al, 'A'
    jb .bad
    cmp al, 'F'
    ja .bad
    sub al, ('A' - 10)
    movzx eax, al
    ret
.bad:
    mov eax, -1
    ret

; ============================================================================
; crypto_hex_decode(rdi = hex_src, rsi = hex_len, rdx = dst, rcx = dst_cap)
;   -> rax = decoded_len (hex_len / 2) or negative error
; ----------------------------------------------------------------------------
; Purpose:   Decodes hexadecimal ASCII string into raw bytes.
;            Accepts both lowercase and uppercase hex digits.
;            Zeroizes any partially written output bytes on invalid input.
; Inputs:    rdi = hex_src pointer
;            rsi = hex_len in bytes (must be even)
;            rdx = dst buffer pointer
;            rcx = dst_cap in bytes
; Return:    rax = hex_len / 2 on success,
;                  AEGIS_ERR_INVAL (-1) on NULL, odd length, or non-hex char,
;                  AEGIS_ERR_OVERFLOW (-5) if dst_cap < hex_len / 2
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_hex_decode:
    CH_PROLOGUE 0
    test rdx, rdx
    jz .inval

    test rsi, rsi
    jz .empty

    test rdi, rdi
    jz .inval

    ; Length must be even
    test rsi, 1
    jnz .inval

    mov r8, rsi
    shr r8, 1                       ; r8 = out_len = hex_len / 2
    cmp rcx, r8
    jb .overflow

    xor r9, r9                      ; src index (0, 2, 4, ...)
    xor r10, r10                    ; dst index (0, 1, 2, ...)

.dec_loop:
    mov al, [rdi + r9]
    call _hex_nibble
    test eax, eax
    js .bad_wipe
    mov r11d, eax
    shl r11d, 4

    mov al, [rdi + r9 + 1]
    call _hex_nibble
    test eax, eax
    js .bad_wipe
    or r11d, eax

    mov [rdx + r10], r11b
    add r9, 2
    inc r10
    cmp r10, r8
    jb .dec_loop

    mov rax, r8
    CH_EPILOGUE 0

.empty:
    xor eax, eax
    CH_EPILOGUE 0

.bad_wipe:
    ; Wipe partially written bytes in dst[0..r10-1]
    test r10, r10
    jz .inval
    mov r12, rdx
    mov rdi, r12
    mov rsi, r10
    call aegis_zeroize
.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    CH_EPILOGUE 0

; ============================================================================
; crypto_zeroize(rdi = ptr, rsi = len) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes memory with zeros and issues an lfence barrier.
; Inputs:    rdi = buffer pointer (if NULL, no-op)
;            rsi = length in bytes
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_zeroize:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .done
    test rsi, rsi
    jz .done

    ; Wipe 8 bytes at a time, then tail bytes, then lfence
    mov rcx, rsi
    shr rcx, 3
    jz .tail
    xor eax, eax
.qloop:
    mov [rdi], rax
    add rdi, 8
    dec rcx
    jnz .qloop

.tail:
    and rsi, 7
    jz .barrier
    xor eax, eax
.bloop:
    mov [rdi], al
    inc rdi
    dec rsi
    jnz .bloop

.barrier:
    lfence
.done:
    xor eax, eax
    CH_EPILOGUE 0

; ============================================================================
; crypto_wipe_stack(rdi = byte_count) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Zeroizes up to byte_count bytes of stack space below the caller's
;            stack frame to scrub residual secret material.
;            Caps wipe size at 65536 bytes to avoid touching guard pages.
; Inputs:    rdi = number of bytes to scrub
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx, r8 (flags)
; Stack:     Dynamic allocation of rounded-up 16-byte stack region
; ============================================================================
crypto_wipe_stack:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .done

    ; Clamp to 65536 bytes
    mov r8, rdi
    cmp r8, 65536
    jbe .align_sz
    mov r8, 65536

.align_sz:
    ; Round up to multiple of 16 bytes
    add r8, 15
    and r8, -16

    sub rsp, r8
    mov rcx, r8
    shr rcx, 3
    xor eax, eax
    mov r9, rsp
.scrub_loop:
    mov [r9], rax
    add r9, 8
    dec rcx
    jnz .scrub_loop

    lfence
    add rsp, r8

.done:
    xor eax, eax
    CH_EPILOGUE 0

; ============================================================================
; crypto_xor_bytes(rdi = dst, rsi = a, rdx = b, rcx = len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes dst[i] = a[i] ^ b[i] for i in [0, len).
;            Uses SSE2 16-byte XMM vector XOR when len >= 16.
; Inputs:    rdi = dst pointer
;            rsi = input A pointer
;            rdx = input B pointer
;            rcx = length in bytes
; Return:    rax = AEGIS_OK (0) on success, AEGIS_ERR_INVAL (-1) on NULL
; Clobbers:  rax, rcx, r8, xmm0, xmm1 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
crypto_xor_bytes:
    CH_PROLOGUE 0
    test rcx, rcx
    jz .ok

    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    xor r8, r8                      ; byte offset

    ; SSE2 16-byte loop
    cmp rcx, 16
    jb .qword_check

.sse_loop:
    movdqu xmm0, [rsi + r8]
    movdqu xmm1, [rdx + r8]
    pxor xmm0, xmm1
    movdqu [rdi + r8], xmm0
    add r8, 16
    mov rax, rcx
    sub rax, r8
    cmp rax, 16
    jae .sse_loop

.qword_check:
    mov rax, rcx
    sub rax, r8
    cmp rax, 8
    jb .byte_check

    mov rax, [rsi + r8]
    xor rax, [rdx + r8]
    mov [rdi + r8], rax
    add r8, 8

.byte_check:
    cmp r8, rcx
    jae .ok

.byte_loop:
    mov al, [rsi + r8]
    xor al, [rdx + r8]
    mov [rdi + r8], al
    inc r8
    cmp r8, rcx
    jb .byte_loop

.ok:
    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0
