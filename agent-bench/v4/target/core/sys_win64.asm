; ============================================================================
; core/sys_win64.asm — Windows x64 OS primitives (kernel32 only, READ-ONLY)
; ============================================================================
; Exported functions follow canonical SysV AMD64 convention:
;   rdi, rsi, rdx, rcx, r8, r9 -> rax
; Internally converts to Win64 ABI (rcx, rdx, r8, r9 + 32B shadow space).
; Preserves all Win64 non-volatile registers (rbx, rbp, rdi, rsi, r12..r15).
; ============================================================================
%include "abi.inc"
%include "errors.inc"

%if AEGIS_WIN64

%define STD_OUTPUT_HANDLE -11
%define MEM_COMMIT        0x1000
%define MEM_RESERVE       0x2000
%define MEM_RELEASE       0x8000
%define PAGE_READWRITE    0x04

extern GetStdHandle
extern WriteFile
extern ExitProcess
extern VirtualAlloc
extern VirtualFree
extern QueryPerformanceCounter
extern QueryPerformanceFrequency

section .bss
    alignb 8
_w64_stdout_handle: resq 1
_w64_qpc_freq:      resq 1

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
    FN_PROLOGUE 48          ; 32B shadow + 8B lpNumberOfBytesWritten + 8B pad
    mov r12, rdi            ; ptr
    mov r13, rsi            ; len
    test r13, r13
    jz .zero

    mov rax, [rel _w64_stdout_handle]
    test rax, rax
    jnz .have_handle
    mov ecx, STD_OUTPUT_HANDLE
    call GetStdHandle
    cmp rax, -1
    je .err_io
    test rax, rax
    jz .err_io
    mov [rel _w64_stdout_handle], rax

.have_handle:
    mov rcx, rax            ; hFile
    mov rdx, r12            ; lpBuffer
    mov r8d, r13d           ; nNumberOfBytesToWrite
    lea r9, [rbp + 40]      ; lpNumberOfBytesWritten
    mov qword [rbp + 40], 0
    mov qword [rsp + 32], 0 ; 5th arg: lpOverlapped = NULL
    call WriteFile
    test eax, eax
    jz .err_io
    mov eax, [rbp + 40]
    FN_EPILOGUE 48

.zero:
    xor rax, rax
    FN_EPILOGUE 48

.err_io:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; sys_exit(rdi=code) -> noreturn
; ----------------------------------------------------------------------------
sys_exit:
    and rsp, -16
    sub rsp, 32
    mov ecx, edi
    call ExitProcess
.hang:
    jmp .hang

; ----------------------------------------------------------------------------
; sys_alloc_pages(rdi=size_bytes) -> rax = ptr or 0 on failure
; ----------------------------------------------------------------------------
sys_alloc_pages:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .fail
    xor ecx, ecx            ; lpAddress = NULL
    mov rdx, rdi            ; dwSize
    mov r8d, (MEM_COMMIT | MEM_RESERVE)
    mov r9d, PAGE_READWRITE
    call VirtualAlloc
    FN_EPILOGUE 32
.fail:
    xor rax, rax
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; sys_free_pages(rdi=ptr, rsi=size_bytes) -> rax = AEGIS_OK or AEGIS_ERR_IO
; ----------------------------------------------------------------------------
sys_free_pages:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .ok
    mov rcx, rdi            ; lpAddress
    xor edx, edx            ; dwSize = 0 for MEM_RELEASE
    mov r8d, MEM_RELEASE
    call VirtualFree
    test eax, eax
    jz .err
.ok:
    xor rax, rax
    FN_EPILOGUE 32
.err:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; sys_monotonic_ns() -> rax = monotonic nanoseconds
; ----------------------------------------------------------------------------
sys_monotonic_ns:
    FN_PROLOGUE 48          ; 32B shadow + 16B local QPC storage
    mov rax, [rel _w64_qpc_freq]
    test rax, rax
    jnz .have_freq
    lea rcx, [rbp + 32]
    call QueryPerformanceFrequency
    mov rax, [rbp + 32]
    test rax, rax
    jnz .store_freq
    mov rax, 10000000
.store_freq:
    mov [rel _w64_qpc_freq], rax
.have_freq:
    mov r12, rax
    lea rcx, [rbp + 32]
    call QueryPerformanceCounter
    mov rax, [rbp + 32]
    mov rcx, 1000000000
    mul rcx                 ; rdx:rax = ticks * 1e9
    div r12                 ; rax = ns
    FN_EPILOGUE 48

%else
; Non-win64 placeholder so object is valid if assembled
section .text
%endif
