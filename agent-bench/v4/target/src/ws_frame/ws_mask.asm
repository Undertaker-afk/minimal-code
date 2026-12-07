; ============================================================================
; src/ws_frame/ws_mask.asm — High-Speed SSE2 / Qword / Scalar XOR Masking
; ============================================================================
; Implements RFC 6455 §5.3 client-to-server masking and server-side unmasking:
;   masked[i] = plain[i] ^ mask[(i + phase_offset) & 3]
;
; Guarantees:
;   - Handles arbitrary buffer alignment (0..15) and arbitrary lengths (0..N).
;   - Handles chunked streaming via `phase_offset` (0..3), returning the
;     updated `phase_offset` in `rax` for the next contiguous chunk.
;   - Strict buffer bounds: NEVER reads or writes before `buf` or at/past
;     `buf + len` (safe right up to page boundaries / guard canary bytes).
;   - Baseline x86-64 + SSE2 only (uses volatile xmm0..xmm4; xmm6..xmm15
;     are never touched).
; ============================================================================
default rel

%include "ws_frame.inc"

section .text
global ws_xor_mask
global ws_xor_mask_copy
global ws_xor_mask_from_bytes
global ws_xor_mask_copy_from_bytes
global ws_mask_rotate_key
global ws_mask_build_vec16

; ----------------------------------------------------------------------------
; ws_xor_mask(rdi=buf, rsi=len, rdx=mask_key32, rcx=phase_offset) -> rax
; Purpose:   In-place RFC 6455 XOR masking/unmasking using SSE2 pxor (64B/16B),
;            qword (8B), and scalar (1B) tail without buffer overrun.
; Inputs:    rdi = buf (may be NULL only when len == 0)
;            rsi = len (byte count)
;            rdx = mask_key32 (wire byte 0 in bits 0..7, byte 3 in bits 24..31)
;            rcx = phase_offset (only low 2 bits used: 0..3)
; Return:    rax = updated phase_offset ((phase_offset + len) & 3), in [0, 3],
;                  or AEGIS_ERR_INVAL (-1) if buf == NULL and len > 0.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 0 (16-byte aligned, no local allocations).
; ----------------------------------------------------------------------------
ws_xor_mask:
    FN_PROLOGUE 0

    ; Zero-length fast path: return phase_offset & 3
    test rsi, rsi
    jnz .non_zero
    mov rax, rcx
    and rax, 3
    FN_EPILOGUE 0

.non_zero:
    test rdi, rdi
    jz .inval

    ; Compute next_phase = ((phase_offset & 3) + len) & 3 in r10
    mov r10, rcx
    and r10, 3
    add r10, rsi
    and r10, 3

    ; Rotate 32-bit mask key right by (phase & 3) * 8 so al == mask[phase & 3]
    mov eax, edx
    and ecx, 3
    shl ecx, 3
    ror eax, cl

    ; For short buffers (< 16 bytes), skip alignment prologue and SSE2 loops
    cmp rsi, 16
    jb .tail_qword_or_bytes

    ; Align destination pointer rdi to 16-byte boundary using scalar bytes
    mov r8, rdi
    and r8, 15
    jz .sse2_ready

    mov r9, 16
    sub r9, r8                  ; head_bytes in [1..15], strictly < rsi (>= 16)
    sub rsi, r9
.align_head_loop:
    xor byte [rdi], al
    ror eax, 8
    inc rdi
    dec r9
    jnz .align_head_loop

.sse2_ready:
    ; Check if >= 16 bytes remain after aligning rdi
    cmp rsi, 16
    jb .tail_qword_or_bytes

    ; Broadcast rotated 32-bit mask key in eax into all 4 lanes of xmm0
    movd xmm0, eax
    pshufd xmm0, xmm0, 0x00

    ; 4x unrolled 64-byte SSE2 aligned loop
    mov r8, rsi
    shr r8, 6                   ; count = rsi / 64
    jz .sse2_16_check
.sse2_64_loop:
    movdqa xmm1, [rdi]
    movdqa xmm2, [rdi + 16]
    movdqa xmm3, [rdi + 32]
    movdqa xmm4, [rdi + 48]
    pxor xmm1, xmm0
    pxor xmm2, xmm0
    pxor xmm3, xmm0
    pxor xmm4, xmm0
    movdqa [rdi], xmm1
    movdqa [rdi + 16], xmm2
    movdqa [rdi + 32], xmm3
    movdqa [rdi + 48], xmm4
    add rdi, 64
    dec r8
    jnz .sse2_64_loop
    and rsi, 63

.sse2_16_check:
    ; Single 16-byte SSE2 aligned loop for remaining 16..63 bytes
    mov r8, rsi
    shr r8, 4                   ; count = rsi / 16
    jz .tail_qword_or_bytes
.sse2_16_loop:
    movdqa xmm1, [rdi]
    pxor xmm1, xmm0
    movdqa [rdi], xmm1
    add rdi, 16
    dec r8
    jnz .sse2_16_loop
    and rsi, 15

.tail_qword_or_bytes:
    ; Remaining rsi is in [0..15]
    cmp rsi, 8
    jb .tail_bytes

    ; 8-byte qword step (8 is a multiple of 4, so mask phase is unchanged)
    mov r8d, eax
    mov r9, r8
    shl r9, 32
    or r8, r9
    xor qword [rdi], r8
    add rdi, 8
    sub rsi, 8

.tail_bytes:
    ; Remaining rsi is in [0..7]
    test rsi, rsi
    jz .done
.tail_byte_loop:
    xor byte [rdi], al
    ror eax, 8
    inc rdi
    dec rsi
    jnz .tail_byte_loop

.done:
    mov rax, r10
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_xor_mask_copy(rdi=dst, rsi=src, rdx=len, rcx=mask_key32, r8=phase_offset) -> rax
; Purpose:   Out-of-place RFC 6455 XOR masking/unmasking from src into dst.
;            Aligns dst to 16 bytes for movdqa stores while using movdqu for
;            unaligned src loads. Safely handles dst == src or overlapping
;            buffers.
; Inputs:    rdi = dst pointer
;            rsi = src pointer
;            rdx = len (byte count)
;            rcx = mask_key32
;            r8  = phase_offset (0..3)
; Return:    rax = updated phase_offset ((phase_offset + len) & 3),
;                  or AEGIS_ERR_INVAL if len > 0 and (dst == 0 || src == 0).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_xor_mask_copy:
    FN_PROLOGUE 0

    test rdx, rdx
    jnz .non_zero
    mov rax, r8
    and rax, 3
    FN_EPILOGUE 0

.non_zero:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    ; If dst == src, delegate directly to in-place routine
    cmp rdi, rsi
    jne .check_overlap
    mov rsi, rdx
    mov rdx, rcx
    mov rcx, r8
    call ws_xor_mask
    FN_EPILOGUE 0

.check_overlap:
    ; Check backward overlap: (dst > src) && (dst < src + len)
    jb .forward_copy
    lea r9, [rsi + rdx]
    cmp rdi, r9
    jb .backward_overlap

.forward_copy:
    ; Compute next_phase = ((phase_offset & 3) + len) & 3 in r10
    mov r10, r8
    and r10, 3
    add r10, rdx
    and r10, 3

    ; Rotate 32-bit mask key right by (phase & 3) * 8
    mov eax, ecx
    mov rcx, r8
    and ecx, 3
    shl ecx, 3
    ror eax, cl

    ; Short buffer (< 16 bytes) -> scalar/qword tail
    cmp rdx, 16
    jb .copy_tail_qword_or_bytes

    ; Align dst (rdi) to 16-byte boundary
    mov r8, rdi
    and r8, 15
    jz .copy_sse2_ready

    mov r9, 16
    sub r9, r8                  ; 1..15 head bytes (< rdx)
    sub rdx, r9
.copy_align_loop:
    mov r11b, [rsi]
    xor r11b, al
    mov [rdi], r11b
    ror eax, 8
    inc rsi
    inc rdi
    dec r9
    jnz .copy_align_loop

.copy_sse2_ready:
    cmp rdx, 16
    jb .copy_tail_qword_or_bytes

    movd xmm0, eax
    pshufd xmm0, xmm0, 0x00

    ; 4x unrolled 64-byte loop (unaligned src load, aligned dst store)
    mov r8, rdx
    shr r8, 6
    jz .copy_sse2_16_check
.copy_sse2_64_loop:
    movdqu xmm1, [rsi]
    movdqu xmm2, [rsi + 16]
    movdqu xmm3, [rsi + 32]
    movdqu xmm4, [rsi + 48]
    pxor xmm1, xmm0
    pxor xmm2, xmm0
    pxor xmm3, xmm0
    pxor xmm4, xmm0
    movdqa [rdi], xmm1
    movdqa [rdi + 16], xmm2
    movdqa [rdi + 32], xmm3
    movdqa [rdi + 48], xmm4
    add rsi, 64
    add rdi, 64
    dec r8
    jnz .copy_sse2_64_loop
    and rdx, 63

.copy_sse2_16_check:
    mov r8, rdx
    shr r8, 4
    jz .copy_tail_qword_or_bytes
.copy_sse2_16_loop:
    movdqu xmm1, [rsi]
    pxor xmm1, xmm0
    movdqa [rdi], xmm1
    add rsi, 16
    add rdi, 16
    dec r8
    jnz .copy_sse2_16_loop
    and rdx, 15

.copy_tail_qword_or_bytes:
    cmp rdx, 8
    jb .copy_tail_bytes

    mov r8d, eax
    mov r9, r8
    shl r9, 32
    or r8, r9
    mov r11, [rsi]
    xor r11, r8
    mov [rdi], r11
    add rsi, 8
    add rdi, 8
    sub rdx, 8

.copy_tail_bytes:
    test rdx, rdx
    jz .copy_done
.copy_byte_loop:
    mov r11b, [rsi]
    xor r11b, al
    mov [rdi], r11b
    ror eax, 8
    inc rsi
    inc rdi
    dec rdx
    jnz .copy_byte_loop

.copy_done:
    mov rax, r10
    FN_EPILOGUE 0

.backward_overlap:
    ; Overlapping backward copy when dst > src && dst < src + len
    ; Walk i = len - 1 down to 0, selecting mask byte (i + phase) & 3
    mov r10, r8
    and r10, 3
    add r10, rdx
    and r10, 3

    mov r9, rdx
.back_loop:
    dec r9
    mov rax, r9
    add rax, r8
    and eax, 3
    mov r11d, ecx               ; mask_key32
    push rcx
    mov ecx, eax
    shl ecx, 3
    shr r11d, cl
    pop rcx
    mov al, [rsi + r9]
    xor al, r11b
    mov [rdi + r9], al
    test r9, r9
    jnz .back_loop

    mov rax, r10
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_xor_mask_from_bytes(rdi=buf, rsi=len, rdx=mask4_ptr, rcx=phase_offset) -> rax
; Purpose:   Convenience wrapper loading 4-byte mask from memory pointer.
; Inputs:    rdi = buf, rsi = len, rdx = pointer to 4-byte mask key, rcx = phase
; Return:    rax = updated phase (0..3) or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm4.
; Stack:     Leaf tail-call wrapper.
; ----------------------------------------------------------------------------
ws_xor_mask_from_bytes:
    test rdx, rdx
    jz .inval
    mov edx, [rdx]
    jmp ws_xor_mask
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_xor_mask_copy_from_bytes(rdi=dst, rsi=src, rdx=len, rcx=mask4_ptr, r8=phase) -> rax
; Purpose:   Out-of-place masking wrapper loading 4-byte mask from memory ptr.
; Inputs:    rdi = dst, rsi = src, rdx = len, rcx = ptr to 4B key, r8 = phase
; Return:    rax = updated phase (0..3) or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm4.
; Stack:     Leaf tail-call wrapper.
; ----------------------------------------------------------------------------
ws_xor_mask_copy_from_bytes:
    test rcx, rcx
    jz .inval
    mov ecx, [rcx]
    jmp ws_xor_mask_copy
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_mask_rotate_key(edi=mask_key32, esi=phase_offset) -> eax
; Purpose:   Rotates a 32-bit mask key right by (phase_offset & 3) * 8 bits.
; Inputs:    edi = mask_key32, esi = phase_offset.
; Return:    eax = rotated 32-bit mask key.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_mask_rotate_key:
    mov eax, edi
    mov ecx, esi
    and ecx, 3
    shl ecx, 3
    ror eax, cl
    ret

; ----------------------------------------------------------------------------
; ws_mask_build_vec16(edi=mask_key32, esi=phase_offset, rdx=out16_ptr) -> rax
; Purpose:   Writes 4 rotated copies (16 bytes) of mask_key32 into out16_ptr.
; Inputs:    edi = mask_key32, esi = phase_offset, rdx = 16-byte output buffer.
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, xmm0.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_mask_build_vec16:
    test rdx, rdx
    jz .inval
    mov eax, edi
    mov ecx, esi
    and ecx, 3
    shl ecx, 3
    ror eax, cl
    movd xmm0, eax
    pshufd xmm0, xmm0, 0x00
    movdqu [rdx], xmm0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
