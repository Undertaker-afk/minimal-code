; ============================================================================
; core/abi.inc — Dual-ABI (win64 / elf64) & frame macros (READ-ONLY)
; ============================================================================
; Canonical internal convention across all modules:
;   Arguments 1..6 : rdi, rsi, rdx, rcx, r8, r9
;   Return value   : rax (optional 2nd value in rdx)
;   Callee-saved   : rbx, rbp, r12, r13, r14, r15
;   OS/Win64 calls : encapsulated in core/sys_win64.asm (handles 32B shadow +
;                    16B stack alignment + Win64 arg registers rcx,rdx,r8,r9).
; ============================================================================
%ifndef AEGIS_CORE_ABI_INC
%define AEGIS_CORE_ABI_INC

%ifidn __OUTPUT_FORMAT__, win64
    %define AEGIS_WIN64 1
    %define AEGIS_LINUX 0
%else
    %define AEGIS_WIN64 0
    %define AEGIS_LINUX 1
%endif

; ----------------------------------------------------------------------------
; FN_PROLOGUE [frame_bytes]
;   frame_bytes MUST be a multiple of 16 (defaults to 0).
;   Entry RSP is 16n+8 -> 6 pushes (48B) -> 16n+8 -> sub (8 + frame_bytes) -> 16n.
;   Sets rbp = rsp after stack allocation for convenient local addressing.
; ----------------------------------------------------------------------------
%macro FN_PROLOGUE 0-1 0
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    sub rsp, (8 + %1)
    mov rbp, rsp
%endmacro

%macro FN_EPILOGUE 0-1 0
    add rsp, (8 + %1)
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret
%endmacro

; ----------------------------------------------------------------------------
; WIN64_SAVE_XMM6_15 / WIN64_RESTORE_XMM6_15
;   Helper for functions that use xmm6..xmm15 when adhering to Win64 ABI.
;   Allocates 160 bytes (10 * 16B) on the stack (already 16-byte aligned).
; ----------------------------------------------------------------------------
%macro WIN64_SAVE_XMM6_15 0
%if AEGIS_WIN64
    sub rsp, 160
    movdqu [rsp + 0],   xmm6
    movdqu [rsp + 16],  xmm7
    movdqu [rsp + 32],  xmm8
    movdqu [rsp + 48],  xmm9
    movdqu [rsp + 64],  xmm10
    movdqu [rsp + 80],  xmm11
    movdqu [rsp + 96],  xmm12
    movdqu [rsp + 112], xmm13
    movdqu [rsp + 128], xmm14
    movdqu [rsp + 144], xmm15
%endif
%endmacro

%macro WIN64_RESTORE_XMM6_15 0
%if AEGIS_WIN64
    movdqu xmm6,  [rsp + 0]
    movdqu xmm7,  [rsp + 16]
    movdqu xmm8,  [rsp + 32]
    movdqu xmm9,  [rsp + 48]
    movdqu xmm10, [rsp + 64]
    movdqu xmm11, [rsp + 80]
    movdqu xmm12, [rsp + 96]
    movdqu xmm13, [rsp + 112]
    movdqu xmm14, [rsp + 128]
    movdqu xmm15, [rsp + 144]
    add rsp, 160
%endif
%endmacro

; ----------------------------------------------------------------------------
; OS Process Entry Wrapper -> calls canonical aegis_main(), then sys_exit(rax)
; ----------------------------------------------------------------------------
%macro DEFINE_OS_ENTRY 1
global aegis_os_entry
extern sys_exit
extern %1
section .text
aegis_os_entry:
%if AEGIS_WIN64
    ; Ensure 16-byte alignment before call (PE entrypoint rsp is 16n+8)
    and rsp, -16
    sub rsp, 32
    call %1
    mov rdi, rax
    call sys_exit
%else
    ; ELF _start rsp is 16n
    and rsp, -16
    call %1
    mov rdi, rax
    call sys_exit
%endif
%endmacro

%endif
