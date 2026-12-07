; ============================================================================
; core/test_rt.asm — Pure-NASM Test Output & Number Formatting (READ-ONLY)
; ============================================================================
%include "abi.inc"

extern sys_write_stdout

section .rodata
_tr_sum_1: db "Summary: ", 0
_tr_sum_2: db " passed, ", 0
_tr_sum_3: db " failed", 10, 0

section .text
global aegis_test_print_str
global aegis_test_print_u64
global aegis_test_print_i64
global aegis_test_summary

; ----------------------------------------------------------------------------
; aegis_test_print_str(rdi=cstr)
; ----------------------------------------------------------------------------
aegis_test_print_str:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .done
    xor rcx, rcx
.len_loop:
    cmp byte [rdi + rcx], 0
    je .write
    inc rcx
    jmp .len_loop
.write:
    mov rsi, rcx
    call sys_write_stdout
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; aegis_test_print_u64(rdi=val)
; ----------------------------------------------------------------------------
aegis_test_print_u64:
    FN_PROLOGUE 32          ; 32B scratch buffer on stack
    lea r12, [rbp + 31]     ; write backward from end
    mov byte [r12], 0
    mov rax, rdi
    mov rcx, 10
    test rax, rax
    jnz .div_loop
    dec r12
    mov byte [r12], '0'
    jmp .emit
.div_loop:
    test rax, rax
    jz .emit
    xor edx, edx
    div rcx
    add dl, '0'
    dec r12
    mov [r12], dl
    jmp .div_loop
.emit:
    lea rsi, [rbp + 31]
    sub rsi, r12
    mov rdi, r12
    call sys_write_stdout
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; aegis_test_print_i64(rdi=val)
; ----------------------------------------------------------------------------
aegis_test_print_i64:
    FN_PROLOGUE 16
    test rdi, rdi
    jns .pos
    mov r12, rdi
    mov byte [rbp], '-'
    mov rdi, rbp
    mov rsi, 1
    call sys_write_stdout
    mov rdi, r12
    neg rdi
.pos:
    call aegis_test_print_u64
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; aegis_test_summary(rdi=pass_cnt, rsi=fail_cnt)
; ----------------------------------------------------------------------------
aegis_test_summary:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    lea rdi, [rel _tr_sum_1]
    call aegis_test_print_str
    mov rdi, r12
    call aegis_test_print_u64
    lea rdi, [rel _tr_sum_2]
    call aegis_test_print_str
    mov rdi, r13
    call aegis_test_print_u64
    lea rdi, [rel _tr_sum_3]
    call aegis_test_print_str
    FN_EPILOGUE 0
