; ============================================================================
; core/arena.asm — Page-backed monotonic arena allocator (READ-ONLY)
; ============================================================================
%include "abi.inc"
%include "types.inc"
%include "errors.inc"

extern sys_alloc_pages
extern sys_free_pages

section .text
global aegis_arena_init
global aegis_arena_alloc
global aegis_arena_reset
global aegis_arena_destroy

; ----------------------------------------------------------------------------
; aegis_arena_init(rdi=arena*, rsi=cap_bytes) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
aegis_arena_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov r12, rdi
    ; Round capacity up to 4096-byte page boundary
    add rsi, 4095
    and rsi, -4096
    mov r13, rsi
    mov rdi, r13
    call sys_alloc_pages
    test rax, rax
    jz .nomem
    mov [r12 + aegis_arena.base], rax
    mov [r12 + aegis_arena.cap], r13
    mov qword [r12 + aegis_arena.offset], 0
    mov qword [r12 + aegis_arena.flags], 0
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; aegis_arena_alloc(rdi=arena*, rsi=size, rdx=align_pow2) -> rax = ptr or 0
; ----------------------------------------------------------------------------
aegis_arena_alloc:
    test rdi, rdi
    jz .null
    test rdx, rdx
    jnz .check_align
    mov rdx, 16
.check_align:
    lea rax, [rdx - 1]
    test rdx, rax
    jnz .null

    mov r8, [rdi + aegis_arena.offset]
    add r8, rax
    not rax
    and r8, rax             ; aligned offset
    mov r9, r8
    add r9, rsi
    jc .null
    cmp r9, [rdi + aegis_arena.cap]
    ja .null
    mov [rdi + aegis_arena.offset], r9
    mov rax, [rdi + aegis_arena.base]
    add rax, r8
    ret
.null:
    xor rax, rax
    ret

; ----------------------------------------------------------------------------
; aegis_arena_reset(rdi=arena*) -> void
; ----------------------------------------------------------------------------
aegis_arena_reset:
    test rdi, rdi
    jz .done
    mov qword [rdi + aegis_arena.offset], 0
.done:
    ret

; ----------------------------------------------------------------------------
; aegis_arena_destroy(rdi=arena*) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
aegis_arena_destroy:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov rdi, [r12 + aegis_arena.base]
    mov rsi, [r12 + aegis_arena.cap]
    test rdi, rdi
    jz .zero
    call sys_free_pages
    mov qword [r12 + aegis_arena.base], 0
    mov qword [r12 + aegis_arena.cap], 0
    mov qword [r12 + aegis_arena.offset], 0
    FN_EPILOGUE 0
.zero:
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
