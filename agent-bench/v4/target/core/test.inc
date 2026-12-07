; ============================================================================
; core/test.inc — Pure-NASM Test Runner Macros (READ-ONLY)
; ============================================================================
%ifndef AEGIS_CORE_TEST_INC
%define AEGIS_CORE_TEST_INC

%include "abi.inc"
%include "errors.inc"

extern sys_write_stdout
extern aegis_consttime_eq
extern aegis_test_print_str
extern aegis_test_print_u64
extern aegis_test_print_i64
extern aegis_test_summary

section .bss
    global aegis_test_pass_cnt
    global aegis_test_fail_cnt
    global aegis_test_cur_fail
aegis_test_pass_cnt: resq 1
aegis_test_fail_cnt: resq 1
aegis_test_cur_fail: resq 1

section .rodata
_t_pass_prefix: db "[PASS] ", 0
_t_fail_prefix: db "[FAIL] ", 0
_t_nl:          db 10, 0
_t_line_msg:    db " (line ", 0
_t_exp_msg:     db "): expected=", 0
_t_got_msg:     db ", got=", 0
_t_mem_msg:     db "): memory mismatch at offset=", 0
_t_suite_hdr:   db "=== Test Suite: ", 0
_t_suite_end:   db " ===", 10, 0

; Begin a test suite inside aegis_main
%macro TEST_SUITE_BEGIN 1
    section .rodata
    %%sname: db %1, 0
    section .text
    xor rax, rax
    mov [rel aegis_test_pass_cnt], rax
    mov [rel aegis_test_fail_cnt], rax
    mov [rel aegis_test_cur_fail], rax
    lea rdi, [rel _t_suite_hdr]
    call aegis_test_print_str
    lea rdi, [rel %%sname]
    call aegis_test_print_str
    lea rdi, [rel _t_suite_end]
    call aegis_test_print_str
%endmacro

%macro TEST_SUITE_END 0
    mov rdi, [rel aegis_test_pass_cnt]
    mov rsi, [rel aegis_test_fail_cnt]
    call aegis_test_summary
    ; return 0 if fail == 0 else 1
    xor rax, rax
    mov rcx, [rel aegis_test_fail_cnt]
    test rcx, rcx
    jz %%ok
    mov rax, 1
%%ok:
%endmacro

; Call a test function: TEST_RUN "case_name", test_fn_label
%macro TEST_RUN 2
    section .rodata
    %%cname: db %1, 0
    section .text
    xor rax, rax
    mov [rel aegis_test_cur_fail], rax
    call %2
    mov rax, [rel aegis_test_cur_fail]
    test rax, rax
    jnz %%failed
    inc qword [rel aegis_test_pass_cnt]
    lea rdi, [rel _t_pass_prefix]
    call aegis_test_print_str
    lea rdi, [rel %%cname]
    call aegis_test_print_str
    lea rdi, [rel _t_nl]
    call aegis_test_print_str
    jmp %%done
%%failed:
    inc qword [rel aegis_test_fail_cnt]
    lea rdi, [rel _t_fail_prefix]
    call aegis_test_print_str
    lea rdi, [rel %%cname]
    call aegis_test_print_str
    lea rdi, [rel _t_nl]
    call aegis_test_print_str
%%done:
%endmacro

; Internal helper to record a numeric assertion failure
%macro _ASSERT_FAIL_I64 3
    push rax
    push rcx
    push rdx
    push rdi
    push rsi
    push r8
    push r9
    push r10
    push r11
    push rbx                ; 10 regs = 80B (aligned)
    push %1
    push %2                 ; +2 = 96B (aligned 16n before calls)
    mov qword [rel aegis_test_cur_fail], 1
    lea rdi, [rel _t_line_msg]
    call aegis_test_print_str
    mov rdi, %3
    call aegis_test_print_u64
    lea rdi, [rel _t_exp_msg]
    call aegis_test_print_str
    pop rdi                 ; expected (%2) -> rsp is 16n+8
    pop rbx                 ; actual (%1)   -> rsp is 16n
    push rbx
    sub rsp, 8              ; keep 16n before call
    call aegis_test_print_i64
    lea rdi, [rel _t_got_msg]
    call aegis_test_print_str
    add rsp, 8
    pop rdi                 ; actual (%1) -> rsp is 16n
    call aegis_test_print_i64
    lea rdi, [rel _t_nl]
    call aegis_test_print_str
    pop rbx
    pop r11
    pop r10
    pop r9
    pop r8
    pop rsi
    pop rdi
    pop rdx
    pop rcx
    pop rax
%endmacro

; ASSERT_EQ actual, expected  (64-bit signed/unsigned equality)
%macro ASSERT_EQ 2
    push r10
    push r11
    mov r10, %1
    mov r11, %2
    cmp r10, r11
    je %%ok
    _ASSERT_FAIL_I64 r10, r11, __LINE__
%%ok:
    pop r11
    pop r10
%endmacro

; ASSERT_NE actual, unexpected
%macro ASSERT_NE 2
    push r10
    push r11
    mov r10, %1
    mov r11, %2
    cmp r10, r11
    jne %%ok
    _ASSERT_FAIL_I64 r10, r11, __LINE__
%%ok:
    pop r11
    pop r10
%endmacro

; ASSERT_LT actual, limit (signed)
%macro ASSERT_LT 2
    push r10
    push r11
    mov r10, %1
    mov r11, %2
    cmp r10, r11
    jl %%ok
    _ASSERT_FAIL_I64 r10, r11, __LINE__
%%ok:
    pop r11
    pop r10
%endmacro

; ASSERT_GE actual, min (signed)
%macro ASSERT_GE 2
    push r10
    push r11
    mov r10, %1
    mov r11, %2
    cmp r10, r11
    jge %%ok
    _ASSERT_FAIL_I64 r10, r11, __LINE__
%%ok:
    pop r11
    pop r10
%endmacro

; ASSERT_MEM_EQ ptr1, ptr2, len
%macro ASSERT_MEM_EQ 3
    push rax
    push rcx
    push rdx
    push rdi
    push rsi
    push r8
    push r9
    push r10
    push r11
    sub rsp, 8              ; 9 pushes + 8 = 80B (16n)
    push %1
    push %2
    push %3
    pop rdx
    pop rsi
    pop rdi
    xor rcx, rcx
%%loop:
    cmp rcx, rdx
    jge %%ok
    mov al, [rdi + rcx]
    mov r8b, [rsi + rcx]
    cmp al, r8b
    jne %%fail
    inc rcx
    jmp %%loop
%%fail:
    push rcx
    sub rsp, 8              ; 16n before calls
    mov qword [rel aegis_test_cur_fail], 1
    lea rdi, [rel _t_mem_msg]
    call aegis_test_print_str
    add rsp, 8
    pop rdi
    call aegis_test_print_u64
    lea rdi, [rel _t_nl]
    call aegis_test_print_str
%%ok:
    add rsp, 8
    pop r11
    pop r10
    pop r9
    pop r8
    pop rsi
    pop rdi
    pop rdx
    pop rcx
    pop rax
%endmacro

%endif
