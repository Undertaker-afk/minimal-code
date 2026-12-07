; ============================================================================
; core/sys_linux.asm — Linux x86-64 raw syscall OS primitives (READ-ONLY)
; ============================================================================
%include "abi.inc"
%include "errors.inc"

%if AEGIS_LINUX

%define SYS_WRITE          1
%define SYS_MMAP           9
%define SYS_MUNMAP         11
%define SYS_CLOCK_GETTIME  228
%define SYS_EXIT_GROUP     231

%define PROT_READ          1
%define PROT_WRITE         2
%define MAP_PRIVATE        2
%define MAP_ANONYMOUS      0x20
%define CLOCK_MONOTONIC    1

section .text
global sys_write_stdout
global sys_exit
global sys_alloc_pages
global sys_free_pages
global sys_monotonic_ns

; ----------------------------------------------------------------------------
; sys_write_stdout(rdi=ptr, rsi=len) -> rax = bytes written or negative err
; ----------------------------------------------------------------------------
sys_write_stdout:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    xor r14, r14            ; total written
.loop:
    cmp r14, r13
    jge .done
    mov rax, SYS_WRITE
    mov rdi, 1              ; fd = stdout
    lea rsi, [r12 + r14]
    mov rdx, r13
    sub rdx, r14
    syscall
    cmp rax, -4             ; EINTR
    je .loop
    test rax, rax
    js .err
    jz .done
    add r14, rax
    jmp .loop
.done:
    mov rax, r14
    FN_EPILOGUE 0
.err:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; sys_exit(rdi=code) -> noreturn
; ----------------------------------------------------------------------------
sys_exit:
    mov rax, SYS_EXIT_GROUP
    syscall
.hang:
    jmp .hang

; ----------------------------------------------------------------------------
; sys_alloc_pages(rdi=size_bytes) -> rax = ptr or 0
; ----------------------------------------------------------------------------
sys_alloc_pages:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .fail
    mov rsi, rdi            ; len
    xor rdi, rdi            ; addr = NULL
    mov rdx, (PROT_READ | PROT_WRITE)
    mov r10, (MAP_PRIVATE | MAP_ANONYMOUS)
    mov r8, -1              ; fd = -1
    xor r9, r9              ; offset = 0
    mov rax, SYS_MMAP
    syscall
    cmp rax, -4096
    ja .fail
    FN_EPILOGUE 0
.fail:
    xor rax, rax
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; sys_free_pages(rdi=ptr, rsi=size_bytes) -> rax = AEGIS_OK or AEGIS_ERR_IO
; ----------------------------------------------------------------------------
sys_free_pages:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .ok
    mov rax, SYS_MUNMAP
    syscall
    test rax, rax
    js .err
.ok:
    xor rax, rax
    FN_EPILOGUE 0
.err:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; sys_monotonic_ns() -> rax = monotonic nanoseconds
; ----------------------------------------------------------------------------
sys_monotonic_ns:
    FN_PROLOGUE 16
    mov eax, SYS_CLOCK_GETTIME
    mov edi, CLOCK_MONOTONIC
    mov rsi, rbp            ; struct timespec { sec: dq, nsec: dq }
    syscall
    mov rax, [rbp]
    mov rcx, 1000000000
    mul rcx
    add rax, [rbp + 8]
    FN_EPILOGUE 16

%else
section .text
%endif
