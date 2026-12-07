; ============================================================================
; src/ws_compress/bitstream.asm — Streaming LSB-First Bit-Reader & Bit-Writer
; ============================================================================
; Implements RFC 1951 LSB-first bit packing/unpacking with clean suspension
; (AEGIS_ERR_AGAIN) across arbitrary input chunk boundaries, including 1-byte
; incremental refills.
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "ws_compress.inc"

extern aegis_memcpy

section .text
global ws_br_init
global ws_br_set_input
global ws_br_fill
global ws_br_peek_bits
global ws_br_drop_bits
global ws_br_read_bits
global ws_br_align_byte
global ws_br_read_bytes
global ws_br_bytes_consumed
global ws_br_avail_bits

global ws_bw_init
global ws_bw_set_output
global ws_bw_write_bits
global ws_bw_align_byte
global ws_bw_write_bytes
global ws_bw_flush
global ws_bw_bytes_written

; ----------------------------------------------------------------------------
; ws_br_init(rdi=br*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Zero-initialize a ws_bit_reader struct.
; Inputs  : rdi = pointer to ws_bit_reader
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers: rcx
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_init:
    test rdi, rdi
    jz .inval
    xor eax, eax
    mov [rdi + ws_bit_reader.in_ptr], rax
    mov [rdi + ws_bit_reader.in_len], rax
    mov [rdi + ws_bit_reader.in_pos], rax
    mov [rdi + ws_bit_reader.bit_buf], rax
    mov dword [rdi + ws_bit_reader.bit_cnt], eax
    mov dword [rdi + ws_bit_reader.pad0], eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_br_set_input(rdi=br*, rsi=in_ptr, rdx=in_len) -> rax = AEGIS_OK or err
; Purpose : Attach a new input chunk to the bit reader while preserving any
;           unconsumed bits already buffered in bit_buf/bit_cnt.
; Inputs  : rdi = ws_bit_reader*, rsi = input buffer ptr, rdx = input length
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_set_input:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .allow_null
    test rsi, rsi
    jz .inval
.allow_null:
    mov [rdi + ws_bit_reader.in_ptr], rsi
    mov [rdi + ws_bit_reader.in_len], rdx
    mov qword [rdi + ws_bit_reader.in_pos], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_br_fill(rdi=br*, rsi=min_bits) -> rax = AEGIS_OK or AEGIS_ERR_AGAIN
; Purpose : Refill bit_buf from input chunk until bit_cnt >= min_bits or
;           input is exhausted. Never loses bits across AEGIS_ERR_AGAIN.
; Inputs  : rdi = ws_bit_reader*, esi = minimum bits needed [0..56]
; Return  : rax = AEGIS_OK if bit_cnt >= min_bits, else AEGIS_ERR_AGAIN
; Clobbers: rcx, rdx, r8, r9, r10
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_fill:
    test rdi, rdi
    jz .inval
    cmp esi, 56
    ja .inval

    mov r8d, [rdi + ws_bit_reader.bit_cnt]
    cmp r8d, esi
    jae .ok

    mov r9, [rdi + ws_bit_reader.in_pos]
    mov r10, [rdi + ws_bit_reader.in_len]
    mov rdx, [rdi + ws_bit_reader.in_ptr]
    mov rax, [rdi + ws_bit_reader.bit_buf]

.loop:
    cmp r8d, 56
    ja .loop_done
    cmp r9, r10
    jae .loop_done
    movzx r11d, byte [rdx + r9]
    mov ecx, r8d
    shl r11, cl
    or rax, r11
    add r8d, 8
    inc r9
    cmp r8d, esi
    jb .loop

.loop_done:
    mov [rdi + ws_bit_reader.bit_buf], rax
    mov [rdi + ws_bit_reader.bit_cnt], r8d
    mov [rdi + ws_bit_reader.in_pos], r9
    cmp r8d, esi
    jb .again

.ok:
    xor eax, eax
    ret
.again:
    mov rax, AEGIS_ERR_AGAIN
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_br_peek_bits(rdi=br*, rsi=n_bits, rdx=out_val*) -> rax = status
; Purpose : Ensure n_bits are available and return them without consuming.
; Inputs  : rdi = ws_bit_reader*, esi = n_bits [0..32], rdx = uint64_t* out
; Return  : rax = AEGIS_OK or AEGIS_ERR_AGAIN / AEGIS_ERR_INVAL
; Clobbers: rcx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_br_peek_bits:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval
    cmp esi, 32
    ja .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    mov eax, [r12 + ws_bit_reader.bit_cnt]
    cmp eax, r13d
    jae .have_bits

    mov rdi, r12
    mov esi, r13d
    call ws_br_fill
    test rax, rax
    jnz .fail

.have_bits:
    mov rax, [r12 + ws_bit_reader.bit_buf]
    mov ecx, r13d
    mov r8, 1
    shl r8, cl
    dec r8
    and rax, r8
    mov [r14], rax
    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_br_drop_bits(rdi=br*, rsi=n_bits) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Consume n_bits from bit_buf (caller must ensure bit_cnt >= n_bits).
; Inputs  : rdi = ws_bit_reader*, esi = n_bits [0..32]
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_drop_bits:
    test rdi, rdi
    jz .inval
    mov eax, [rdi + ws_bit_reader.bit_cnt]
    cmp esi, eax
    ja .inval
    mov ecx, esi
    shr qword [rdi + ws_bit_reader.bit_buf], cl
    sub eax, esi
    mov [rdi + ws_bit_reader.bit_cnt], eax
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_br_read_bits(rdi=br*, rsi=n_bits, rdx=out_val*) -> rax = status
; Purpose : Atomically read and consume n_bits. If fewer than n_bits are
;           available in the current chunk, returns AEGIS_ERR_AGAIN without
;           consuming any bits.
; Inputs  : rdi = ws_bit_reader*, esi = n_bits [0..32], rdx = uint64_t* out
; Return  : rax = AEGIS_OK or AEGIS_ERR_AGAIN / AEGIS_ERR_INVAL
; Clobbers: rcx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_br_read_bits:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval
    cmp esi, 32
    ja .inval

    mov r12, rdi
    mov r13d, esi
    mov r14, rdx

    mov eax, [r12 + ws_bit_reader.bit_cnt]
    cmp eax, r13d
    jae .have_bits

    mov rdi, r12
    mov esi, r13d
    call ws_br_fill
    test rax, rax
    jnz .fail

.have_bits:
    mov rax, [r12 + ws_bit_reader.bit_buf]
    mov ecx, r13d
    mov r8, 1
    shl r8, cl
    dec r8
    and r8, rax
    mov [r14], r8
    shr rax, cl
    mov [r12 + ws_bit_reader.bit_buf], rax
    sub [r12 + ws_bit_reader.bit_cnt], r13d
    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_br_align_byte(rdi=br*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Discard 0..7 bits to align bit_buf to the next byte boundary.
; Inputs  : rdi = ws_bit_reader*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_align_byte:
    test rdi, rdi
    jz .inval
    mov eax, [rdi + ws_bit_reader.bit_cnt]
    mov ecx, eax
    and ecx, 7
    jz .done
    shr qword [rdi + ws_bit_reader.bit_buf], cl
    sub eax, ecx
    mov [rdi + ws_bit_reader.bit_cnt], eax
.done:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_br_read_bytes(rdi=br*, rsi=dst, rdx=len, rcx=read_out*) -> rax = status
; Purpose : Read up to len byte-aligned bytes, draining whole bytes from
;           bit_buf first, then copying from in_ptr. Returns AEGIS_ERR_AGAIN
;           if fewer than len bytes were available (with *read_out updated).
; Inputs  : rdi = ws_bit_reader*, rsi = dst*, rdx = len, rcx = size_t* read_out
; Return  : rax = AEGIS_OK if all len bytes read, AEGIS_ERR_AGAIN if partial
; Clobbers: r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_br_read_bytes:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    mov qword [rcx], 0
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; br*
    mov r13, rsi                ; dst*
    mov r14, rdx                ; remaining len
    mov r15, rcx                ; read_out*
    xor rbx, rbx                ; total copied = 0

    ; 1. Drain whole bytes from bit_buf
.drain_buf:
    cmp rbx, r14
    jae .done_check
    mov eax, [r12 + ws_bit_reader.bit_cnt]
    cmp eax, 8
    jb .copy_stream
    mov r8, [r12 + ws_bit_reader.bit_buf]
    mov [r13 + rbx], r8b
    shr r8, 8
    mov [r12 + ws_bit_reader.bit_buf], r8
    sub eax, 8
    mov [r12 + ws_bit_reader.bit_cnt], eax
    inc rbx
    jmp .drain_buf

    ; 2. Copy directly from input stream
.copy_stream:
    mov r8, [r12 + ws_bit_reader.in_pos]
    mov r9, [r12 + ws_bit_reader.in_len]
    sub r9, r8                  ; available in chunk
    jz .done_check
    mov r10, r14
    sub r10, rbx                ; needed
    cmp r10, r9
    jbe .cnt_ok
    mov r10, r9
.cnt_ok:
    lea rdi, [r13 + rbx]
    mov rsi, [r12 + ws_bit_reader.in_ptr]
    add rsi, r8
    mov rdx, r10
    ; Save r8, r10 across aegis_memcpy
    push r8
    push r10
    call aegis_memcpy
    pop r10
    pop r8
    add r8, r10
    mov [r12 + ws_bit_reader.in_pos], r8
    add rbx, r10

.done_check:
    mov [r15], rbx
    cmp rbx, r14
    jb .again
.ok:
    xor eax, eax
    FN_EPILOGUE 0
.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_br_bytes_consumed(rdi=br*) -> rax = in_pos
; Purpose : Return number of bytes consumed from the current input chunk.
; Inputs  : rdi = ws_bit_reader*
; Return  : rax = in_pos (0 if br == NULL)
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_bytes_consumed:
    xor eax, eax
    test rdi, rdi
    jz .done
    mov rax, [rdi + ws_bit_reader.in_pos]
.done:
    ret

; ----------------------------------------------------------------------------
; ws_br_avail_bits(rdi=br*) -> rax = total readable bits in reader + chunk
; Purpose : Return total bits currently buffered plus remaining chunk bits.
; Inputs  : rdi = ws_bit_reader*
; Return  : rax = available bits
; Clobbers: rdx
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_br_avail_bits:
    xor eax, eax
    test rdi, rdi
    jz .done
    mov rdx, [rdi + ws_bit_reader.in_len]
    sub rdx, [rdi + ws_bit_reader.in_pos]
    shl rdx, 3
    mov eax, [rdi + ws_bit_reader.bit_cnt]
    add rax, rdx
.done:
    ret

; ============================================================================
; Bit Writer
; ============================================================================

; ----------------------------------------------------------------------------
; ws_bw_init(rdi=bw*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Zero-initialize a ws_bit_writer struct.
; Inputs  : rdi = ws_bit_writer*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_bw_init:
    test rdi, rdi
    jz .inval
    xor eax, eax
    mov [rdi + ws_bit_writer.out_ptr], rax
    mov [rdi + ws_bit_writer.out_cap], rax
    mov [rdi + ws_bit_writer.out_pos], rax
    mov [rdi + ws_bit_writer.bit_buf], rax
    mov dword [rdi + ws_bit_writer.bit_cnt], eax
    mov dword [rdi + ws_bit_writer.pad0], eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_bw_set_output(rdi=bw*, rsi=out_ptr, rdx=out_cap) -> rax = AEGIS_OK or err
; Purpose : Attach an output buffer to the bit writer, resetting out_pos=0.
; Inputs  : rdi = ws_bit_writer*, rsi = out_ptr, rdx = out_cap
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_bw_set_output:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .allow_null
    test rsi, rsi
    jz .inval
.allow_null:
    mov [rdi + ws_bit_writer.out_ptr], rsi
    mov [rdi + ws_bit_writer.out_cap], rdx
    mov qword [rdi + ws_bit_writer.out_pos], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_bw_write_bits(rdi=bw*, rsi=val, rdx=n_bits) -> rax = AEGIS_OK or err
; Purpose : Append n_bits (LSB-first) to bit_buf and flush complete bytes.
; Inputs  : rdi = ws_bit_writer*, rsi = value, edx = n_bits [0..32]
; Return  : rax = AEGIS_OK, AEGIS_ERR_OVERFLOW, or AEGIS_ERR_INVAL
; Clobbers: rcx, r8, r9, r10, r11
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_bw_write_bits:
    test rdi, rdi
    jz .inval
    cmp edx, 32
    ja .inval
    test edx, edx
    jz .ok

    ; Mask value to n_bits
    mov ecx, edx
    mov r8, 1
    shl r8, cl
    dec r8
    and rsi, r8

    mov r9d, [rdi + ws_bit_writer.bit_cnt]
    mov rax, [rdi + ws_bit_writer.bit_buf]
    mov ecx, r9d
    shl rsi, cl
    or rax, rsi
    add r9d, edx

    mov r10, [rdi + ws_bit_writer.out_pos]
    mov r11, [rdi + ws_bit_writer.out_cap]
    mov rcx, [rdi + ws_bit_writer.out_ptr]

.flush_loop:
    cmp r9d, 8
    jb .done
    cmp r10, r11
    jae .overflow
    mov [rcx + r10], al
    inc r10
    shr rax, 8
    sub r9d, 8
    jmp .flush_loop

.done:
    mov [rdi + ws_bit_writer.bit_buf], rax
    mov [rdi + ws_bit_writer.bit_cnt], r9d
    mov [rdi + ws_bit_writer.out_pos], r10
.ok:
    xor eax, eax
    ret
.overflow:
    mov [rdi + ws_bit_writer.bit_buf], rax
    mov [rdi + ws_bit_writer.bit_cnt], r9d
    mov [rdi + ws_bit_writer.out_pos], r10
    mov rax, AEGIS_ERR_OVERFLOW
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_bw_align_byte(rdi=bw*) -> rax = AEGIS_OK or AEGIS_ERR_OVERFLOW
; Purpose : Pad remaining bits (< 8) with zeros and emit the final partial byte.
; Inputs  : rdi = ws_bit_writer*
; Return  : rax = AEGIS_OK, AEGIS_ERR_OVERFLOW, or AEGIS_ERR_INVAL
; Clobbers: r8, r9, r10
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_bw_align_byte:
    test rdi, rdi
    jz .inval
    mov r8d, [rdi + ws_bit_writer.bit_cnt]
    test r8d, r8d
    jz .ok
    mov r9, [rdi + ws_bit_writer.out_pos]
    cmp r9, [rdi + ws_bit_writer.out_cap]
    jae .overflow
    mov r10, [rdi + ws_bit_writer.out_ptr]
    mov al, byte [rdi + ws_bit_writer.bit_buf]
    mov [r10 + r9], al
    inc r9
    mov [rdi + ws_bit_writer.out_pos], r9
    mov qword [rdi + ws_bit_writer.bit_buf], 0
    mov dword [rdi + ws_bit_writer.bit_cnt], 0
.ok:
    xor eax, eax
    ret
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_bw_write_bytes(rdi=bw*, rsi=src, rdx=len) -> rax = AEGIS_OK or err
; Purpose : Align to byte boundary, then copy len bytes directly to output.
; Inputs  : rdi = ws_bit_writer*, rsi = src*, rdx = len
; Return  : rax = AEGIS_OK, AEGIS_ERR_OVERFLOW, or AEGIS_ERR_INVAL
; Clobbers: rcx, r8, r9, r10
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_bw_write_bytes:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok_align
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    call ws_bw_align_byte
    test rax, rax
    jnz .fail

    mov r8, [r12 + ws_bit_writer.out_pos]
    mov r9, r8
    add r9, r14
    jc .overflow
    cmp r9, [r12 + ws_bit_writer.out_cap]
    ja .overflow

    mov rdi, [r12 + ws_bit_writer.out_ptr]
    add rdi, r8
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    mov [r12 + ws_bit_writer.out_pos], r9
    xor eax, eax
    FN_EPILOGUE 0

.ok_align:
    call ws_bw_align_byte
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_bw_flush(rdi=bw*) -> rax = AEGIS_OK or AEGIS_ERR_OVERFLOW
; Purpose : Flush all pending bits to the output buffer (byte-aligned).
; Inputs  : rdi = ws_bit_writer*
; Return  : rax = AEGIS_OK or AEGIS_ERR_OVERFLOW
; Clobbers: r8, r9, r10
; Stack   : leaf (tail-call to ws_bw_align_byte)
; ----------------------------------------------------------------------------
ws_bw_flush:
    jmp ws_bw_align_byte

; ----------------------------------------------------------------------------
; ws_bw_bytes_written(rdi=bw*) -> rax = out_pos
; Purpose : Return number of bytes written to the current output buffer.
; Inputs  : rdi = ws_bit_writer*
; Return  : rax = out_pos (0 if bw == NULL)
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_bw_bytes_written:
    xor eax, eax
    test rdi, rdi
    jz .done
    mov rax, [rdi + ws_bit_writer.out_pos]
.done:
    ret
