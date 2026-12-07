; ============================================================================
; core/ringbuf.asm — Power-of-two circular byte ring buffer (READ-ONLY)
; ============================================================================
%include "abi.inc"
%include "types.inc"
%include "errors.inc"

section .text
global aegis_ring_init
global aegis_ring_reset
global aegis_ring_avail_read
global aegis_ring_avail_write
global aegis_ring_write
global aegis_ring_read
global aegis_ring_peek
global aegis_ring_consume
global aegis_ring_is_high_water

; ----------------------------------------------------------------------------
; aegis_ring_init(rdi=ring*, rsi=backing_buf, rdx=cap_pow2, rcx=high_water)
; Returns: AEGIS_OK or AEGIS_ERR_INVAL
; ----------------------------------------------------------------------------
aegis_ring_init:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    ; Verify cap_pow2 is a power of two: (cap & (cap - 1)) == 0
    lea rax, [rdx - 1]
    test rdx, rax
    jnz .inval
    cmp rcx, rdx
    ja .inval

    mov [rdi + aegis_ring.base], rsi
    mov [rdi + aegis_ring.cap], rdx
    mov qword [rdi + aegis_ring.head], 0
    mov qword [rdi + aegis_ring.tail], 0
    mov qword [rdi + aegis_ring.count], 0
    test rcx, rcx
    jnz .set_hw
    mov rcx, rdx
.set_hw:
    mov [rdi + aegis_ring.high_water], rcx
    xor rax, rax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; aegis_ring_reset(rdi=ring*) -> void
; ----------------------------------------------------------------------------
aegis_ring_reset:
    test rdi, rdi
    jz .done
    mov qword [rdi + aegis_ring.head], 0
    mov qword [rdi + aegis_ring.tail], 0
    mov qword [rdi + aegis_ring.count], 0
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_ring_avail_read(rdi=ring*) -> rax = count
; ----------------------------------------------------------------------------
aegis_ring_avail_read:
    mov rax, [rdi + aegis_ring.count]
    ret

; ----------------------------------------------------------------------------
; aegis_ring_avail_write(rdi=ring*) -> rax = cap - count
; ----------------------------------------------------------------------------
aegis_ring_avail_write:
    mov rax, [rdi + aegis_ring.cap]
    sub rax, [rdi + aegis_ring.count]
    ret

; ----------------------------------------------------------------------------
; aegis_ring_is_high_water(rdi=ring*) -> rax = 1 if count >= high_water else 0
; ----------------------------------------------------------------------------
aegis_ring_is_high_water:
    xor eax, eax
    mov rcx, [rdi + aegis_ring.count]
    cmp rcx, [rdi + aegis_ring.high_water]
    setae al
    ret

; ----------------------------------------------------------------------------
; aegis_ring_write(rdi=ring*, rsi=src, rdx=len) -> rax = bytes written or err
; Writes up to available free space (atomic partial or full: writes min(len, free)).
; ----------------------------------------------------------------------------
aegis_ring_write:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .zero
    test rsi, rsi
    jz .inval

    mov r8, [rdi + aegis_ring.cap]
    mov r9, [rdi + aegis_ring.count]
    mov r10, r8
    sub r10, r9             ; free space
    cmp rdx, r10
    cmova rdx, r10          ; to_write = min(len, free)
    test rdx, rdx
    jz .zero

    mov r11, [rdi + aegis_ring.base]
    mov rcx, [rdi + aegis_ring.tail]
    lea rbx, [r8 - 1]       ; mask = cap - 1
    xor r12, r12            ; i = 0
.loop:
    cmp r12, rdx
    jae .commit
    mov al, [rsi + r12]
    mov [r11 + rcx], al
    inc rcx
    and rcx, rbx
    inc r12
    jmp .loop
.commit:
    mov [rdi + aegis_ring.tail], rcx
    add [rdi + aegis_ring.count], rdx
    mov rax, rdx
    FN_EPILOGUE 0
.zero:
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; aegis_ring_peek(rdi=ring*, rsi=dst, rdx=len, rcx=offset) -> rax = bytes copied
; Reads up to min(len, count - offset) bytes without advancing head.
; ----------------------------------------------------------------------------
aegis_ring_peek:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r9, [rdi + aegis_ring.count]
    cmp rcx, r9
    jae .zero
    sub r9, rcx             ; avail_from_offset
    cmp rdx, r9
    cmova rdx, r9
    test rdx, rdx
    jz .zero
    test rsi, rsi
    jz .inval

    mov r8, [rdi + aegis_ring.cap]
    lea rbx, [r8 - 1]       ; mask
    mov r10, [rdi + aegis_ring.head]
    add r10, rcx
    and r10, rbx            ; start idx
    mov r11, [rdi + aegis_ring.base]
    xor r12, r12
.loop:
    cmp r12, rdx
    jae .done
    mov al, [r11 + r10]
    mov [rsi + r12], al
    inc r10
    and r10, rbx
    inc r12
    jmp .loop
.done:
    mov rax, rdx
    FN_EPILOGUE 0
.zero:
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; aegis_ring_consume(rdi=ring*, rsi=len) -> rax = bytes consumed
; ----------------------------------------------------------------------------
aegis_ring_consume:
    test rdi, rdi
    jz .inval
    mov r8, [rdi + aegis_ring.count]
    cmp rsi, r8
    cmova rsi, r8
    mov r9, [rdi + aegis_ring.cap]
    dec r9                  ; mask
    mov r10, [rdi + aegis_ring.head]
    add r10, rsi
    and r10, r9
    mov [rdi + aegis_ring.head], r10
    sub [rdi + aegis_ring.count], rsi
    mov rax, rsi
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; aegis_ring_read(rdi=ring*, rsi=dst, rdx=len) -> rax = bytes read
; ----------------------------------------------------------------------------
aegis_ring_read:
    FN_PROLOGUE 0
    mov r12, rdi
    xor rcx, rcx            ; offset = 0
    call aegis_ring_peek
    test rax, rax
    jle .done
    mov r13, rax
    mov rdi, r12
    mov rsi, r13
    call aegis_ring_consume
    mov rax, r13
.done:
    FN_EPILOGUE 0
