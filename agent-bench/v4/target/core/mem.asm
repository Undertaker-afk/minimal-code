; ============================================================================
; core/mem.asm — Memory, zeroization, constant-time & endian helpers (READ-ONLY)
; ============================================================================
%include "abi.inc"
%include "errors.inc"

section .text
global aegis_memcpy
global aegis_memmove
global aegis_memset
global aegis_memcmp
global aegis_consttime_eq
global aegis_zeroize
global aegis_bswap32
global aegis_bswap64

; ----------------------------------------------------------------------------
; aegis_memcpy(rdi=dst, rsi=src, rdx=len) -> rax = dst
; ----------------------------------------------------------------------------
aegis_memcpy:
    mov rax, rdi
    test rdx, rdx
    jz .done
    mov rcx, rdx
    shr rcx, 3
    jz .tail
.qloop:
    mov r8, [rsi]
    mov [rdi], r8
    add rsi, 8
    add rdi, 8
    dec rcx
    jnz .qloop
.tail:
    and rdx, 7
    jz .done
.bloop:
    mov r8b, [rsi]
    mov [rdi], r8b
    inc rsi
    inc rdi
    dec rdx
    jnz .bloop
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_memmove(rdi=dst, rsi=src, rdx=len) -> rax = dst
; ----------------------------------------------------------------------------
aegis_memmove:
    mov rax, rdi
    test rdx, rdx
    jz .done
    cmp rdi, rsi
    je .done
    jb aegis_memcpy
    lea r8, [rsi + rdx]
    cmp rdi, r8
    jae aegis_memcpy
    ; Overlapping backward copy
    mov rcx, rdx
.back_loop:
    dec rcx
    mov r8b, [rsi + rcx]
    mov [rdi + rcx], r8b
    test rcx, rcx
    jnz .back_loop
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_memset(rdi=dst, rsi=byte_val, rdx=len) -> rax = dst
; ----------------------------------------------------------------------------
aegis_memset:
    mov rax, rdi
    test rdx, rdx
    jz .done
    movzx r8, sil
    mov r9, 0x0101010101010101
    imul r8, r9
    mov rcx, rdx
    shr rcx, 3
    jz .tail
.qloop:
    mov [rdi], r8
    add rdi, 8
    dec rcx
    jnz .qloop
.tail:
    and rdx, 7
    jz .done
.bloop:
    mov [rdi], sil
    inc rdi
    dec rdx
    jnz .bloop
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_memcmp(rdi=a, rsi=b, rdx=len) -> rax = 0 if equal, <0 if a<b, >0 if a>b
; ----------------------------------------------------------------------------
aegis_memcmp:
    xor rcx, rcx
.loop:
    cmp rcx, rdx
    jae .eq
    movzx eax, byte [rdi + rcx]
    movzx r8d, byte [rsi + rcx]
    sub eax, r8d
    jnz .diff
    inc rcx
    jmp .loop
.eq:
    xor rax, rax
    ret
.diff:
    movsxd rax, eax
    ret

; ----------------------------------------------------------------------------
; aegis_consttime_eq(rdi=a, rsi=b, rdx=len) -> rax = 1 if equal, 0 if different
; ----------------------------------------------------------------------------
aegis_consttime_eq:
    xor r8d, r8d            ; diff accumulator
    xor rcx, rcx
.loop:
    cmp rcx, rdx
    jae .done
    mov al, [rdi + rcx]
    xor al, [rsi + rcx]
    movzx eax, al
    or r8d, eax
    inc rcx
    jmp .loop
.done:
    ; Convert (r8d == 0) to 1 else 0 branchlessly
    xor eax, eax
    test r8d, r8d
    setz al
    ret

; ----------------------------------------------------------------------------
; aegis_zeroize(rdi=ptr, rsi=len) -> void
; ----------------------------------------------------------------------------
aegis_zeroize:
    test rsi, rsi
    jz .done
    xor rcx, rcx
.loop:
    cmp rcx, rsi
    jae .barrier
    mov byte [rdi + rcx], 0
    inc rcx
    jmp .loop
.barrier:
    lfence
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_bswap32(edi=val) -> eax = bswap32(val)
; aegis_bswap64(rdi=val) -> rax = bswap64(val)
; ----------------------------------------------------------------------------
aegis_bswap32:
    mov eax, edi
    bswap eax
    ret

aegis_bswap64:
    mov rax, rdi
    bswap rax
    ret
