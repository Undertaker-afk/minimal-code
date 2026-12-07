; ============================================================================
; tests/core/test_core.asm — Smoke & contract tests for target/core/
; ============================================================================
%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"

extern aegis_memcpy
extern aegis_memmove
extern aegis_memset
extern aegis_memcmp
extern aegis_consttime_eq
extern aegis_zeroize
extern aegis_bswap32
extern aegis_bswap64
extern aegis_ring_init
extern aegis_ring_reset
extern aegis_ring_avail_read
extern aegis_ring_avail_write
extern aegis_ring_write
extern aegis_ring_read
extern aegis_ring_peek
extern aegis_ring_consume
extern aegis_ring_is_high_water
extern aegis_arena_init
extern aegis_arena_alloc
extern aegis_arena_reset
extern aegis_arena_destroy
extern sys_monotonic_ns

DEFINE_OS_ENTRY aegis_main

section .rodata
_pat_hello:   db "AegisWS-Core-Test!", 0
_pat_wrap_a:  db "0123456789AB", 0
_pat_wrap_b:  db "CDEFGHIJ", 0
_pat_expect:  db "456789ABCDEFGHIJ", 0

section .bss
    alignb 16
_buf_a:       resb 64
_buf_b:       resb 64
_ring_mem:    resb 16
_ring_hdr:    resb AEGIS_RING_SIZE
_arena_hdr:   resb AEGIS_ARENA_SIZE

section .text
global aegis_main

; ----------------------------------------------------------------------------
test_mem_ops:
    FN_PROLOGUE 0
    lea rdi, [rel _buf_a]
    mov rsi, 0xAA
    mov rdx, 32
    call aegis_memset

    lea rdi, [rel _buf_a]
    lea rsi, [rel _pat_hello]
    mov rdx, 18
    call aegis_memcpy

    lea rdi, [rel _buf_a]
    lea rsi, [rel _pat_hello]
    mov rdx, 18
    call aegis_consttime_eq
    ASSERT_EQ rax, 1

    ; Flip 1 byte -> consttime_eq == 0
    xor byte [rel _buf_a + 7], 1
    lea rdi, [rel _buf_a]
    lea rsi, [rel _pat_hello]
    mov rdx, 18
    call aegis_consttime_eq
    ASSERT_EQ rax, 0

    ; Overlap memmove forward & backward
    lea rdi, [rel _buf_b]
    lea rsi, [rel _pat_hello]
    mov rdx, 18
    call aegis_memcpy
    lea rdi, [rel _buf_b + 4]
    lea rsi, [rel _buf_b]
    mov rdx, 10
    call aegis_memmove
    lea rdi, [rel _buf_b + 4]
    lea rsi, [rel _pat_hello]
    ASSERT_MEM_EQ rdi, rsi, 10

    ; Zeroize
    lea rdi, [rel _buf_a]
    mov rsi, 32
    call aegis_zeroize
    movzx rax, byte [rel _buf_a]
    ASSERT_EQ rax, 0
    movzx rax, byte [rel _buf_a + 31]
    ASSERT_EQ rax, 0

    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
test_bswap:
    FN_PROLOGUE 0
    mov edi, 0x12345678
    call aegis_bswap32
    mov rcx, 0x78563412
    ASSERT_EQ rax, rcx

    mov rdi, 0x0102030405060708
    call aegis_bswap64
    mov rcx, 0x0807060504030201
    ASSERT_EQ rax, rcx
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
test_ring_wraparound:
    FN_PROLOGUE 0
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _ring_mem]
    mov rdx, 16
    mov rcx, 12
    call aegis_ring_init
    ASSERT_EQ rax, AEGIS_OK

    ; Non-power-of-two must fail
    lea rdi, [rel _buf_a]
    lea rsi, [rel _ring_mem]
    mov rdx, 15
    mov rcx, 10
    call aegis_ring_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    ; Write 12 bytes -> triggers high_water
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _pat_wrap_a]
    mov rdx, 12
    call aegis_ring_write
    ASSERT_EQ rax, 12

    lea rdi, [rel _ring_hdr]
    call aegis_ring_is_high_water
    ASSERT_EQ rax, 1

    ; Consume 4 bytes -> tail=12, head=4, count=8
    lea rdi, [rel _ring_hdr]
    mov rsi, 4
    call aegis_ring_consume
    ASSERT_EQ rax, 4

    ; Write 8 more bytes -> wraps past 16 back to 4
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _pat_wrap_b]
    mov rdx, 8
    call aegis_ring_write
    ASSERT_EQ rax, 8

    lea rdi, [rel _ring_hdr]
    call aegis_ring_avail_read
    ASSERT_EQ rax, 16

    ; Read all 16 bytes -> must match "456789ABCDEFGHIJ"
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _buf_a]
    mov rdx, 16
    call aegis_ring_read
    ASSERT_EQ rax, 16
    lea rdi, [rel _buf_a]
    lea rsi, [rel _pat_expect]
    ASSERT_MEM_EQ rdi, rsi, 16
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
test_arena:
    FN_PROLOGUE 0
    lea rdi, [rel _arena_hdr]
    mov rsi, 4096
    call aegis_arena_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _arena_hdr]
    mov rsi, 100
    mov rdx, 16
    call aegis_arena_alloc
    ASSERT_NE rax, 0
    mov r12, rax
    and r12, 15
    ASSERT_EQ r12, 0

    lea rdi, [rel _arena_hdr]
    mov rsi, 8192
    mov rdx, 16
    call aegis_arena_alloc
    ASSERT_EQ rax, 0

    lea rdi, [rel _arena_hdr]
    call aegis_arena_destroy
    ASSERT_EQ rax, AEGIS_OK
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
test_callee_saved_regs:
    FN_PROLOGUE 0
    mov rbx, 0x1111222233334444
    mov r12, 0x5555666677778888
    mov r13, 0x9999AAAABBBBCCCC
    mov r14, 0xDDDDEEEEFFFF0001
    mov r15, 0x123456789ABCDEF0

    call sys_monotonic_ns
    ASSERT_NE rax, 0

    mov rcx, 0x1111222233334444
    ASSERT_EQ rbx, rcx
    mov rcx, 0x5555666677778888
    ASSERT_EQ r12, rcx
    mov rcx, 0x9999AAAABBBBCCCC
    ASSERT_EQ r13, rcx
    mov rcx, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r14, rcx
    mov rcx, 0x123456789ABCDEF0
    ASSERT_EQ r15, rcx
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "core"
    TEST_RUN "mem_ops", test_mem_ops
    TEST_RUN "bswap", test_bswap
    TEST_RUN "ring_wraparound", test_ring_wraparound
    TEST_RUN "arena", test_arena
    TEST_RUN "callee_saved_regs", test_callee_saved_regs
    TEST_SUITE_END
    FN_EPILOGUE 0
