; ============================================================================
; src/ws_compress/inflate.asm — Streaming RFC 1951 DEFLATE Decompressor
; ============================================================================
; Implements full RFC 1951 Inflate:
;   - BTYPE=00: Stored blocks (with LEN/NLEN complement validation)
;   - BTYPE=01: Fixed Huffman blocks
;   - BTYPE=10: Dynamic Huffman blocks (HLIT/HDIST/HCLEN + RLE 16/17/18)
;   - 9-bit fast lookup table + canonical 15-bit fallback decoder
;   - Full streaming suspension (AEGIS_ERR_AGAIN) at any bit/symbol/RLE boundary
;   - Sliding window (2^8 .. 2^15 bytes) with overlapping dist < len copy
;   - Anti-zip-bomb max_decompressed_size enforcement (AEGIS_ERR_TOO_LARGE)
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "ws_compress.inc"

extern aegis_memset
extern aegis_memcpy
extern ws_br_init
extern ws_br_set_input
extern ws_br_fill
extern ws_br_read_bits
extern ws_br_align_byte
extern ws_br_read_bytes

section .rodata
align 16
; RFC 1951 Section 3.2.7: Code length alphabet permutation
ws_clen_order:
    db 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15, 0

align 16
; RFC 1951 Section 3.2.5: Length base values for symbols 257..285
ws_len_base:
    dw 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31
    dw 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258, 0

align 16
; RFC 1951 Section 3.2.5: Length extra bits for symbols 257..285
ws_len_extra:
    db 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2
    db 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0, 0

align 16
; RFC 1951 Section 3.2.5: Distance base values for symbols 0..29
ws_dist_base:
    dw 1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193
    dw 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577

align 16
; RFC 1951 Section 3.2.5: Distance extra bits for symbols 0..29
ws_dist_extra:
    db 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6
    db 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13

section .text
global ws_inflate_init
global ws_inflate_reset
global ws_inflate_set_limit
global ws_inflate_feed
global ws_inflate_drain
global ws_inflate_step
global ws_inflate_oneshot
global ws_huff_build_table

; ----------------------------------------------------------------------------
; ws_inflate_init(rdi=ctx*, rsi=max_window_bits) -> rax = AEGIS_OK or err
; Purpose : Initialize a ws_inflate_ctx with negotiated window bits (8..15).
;           Sets default max_decompressed_size = WS_DEFAULT_MAX_DECOMP_SIZE.
; Inputs  : rdi = ws_inflate_ctx*, esi = max_window_bits (0 => default 15)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_inflate_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13d, esi
    test r13d, r13d
    jnz .check_wb
    mov r13d, WS_DEFLATE_MAX_WINDOW_BITS
.check_wb:
    cmp r13d, WS_DEFLATE_MIN_WINDOW_BITS
    jb .inval
    cmp r13d, WS_DEFLATE_MAX_WINDOW_BITS
    ja .inval

    mov [r12 + ws_inflate_ctx.max_window_bits], r13d
    mov ecx, r13d
    mov eax, 1
    shl eax, cl
    dec eax
    mov [r12 + ws_inflate_ctx.window_mask], eax
    mov qword [r12 + ws_inflate_ctx.max_decompressed_size], WS_DEFAULT_MAX_DECOMP_SIZE

    mov rdi, r12
    call ws_inflate_reset
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_inflate_reset(rdi=ctx*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Reset inflate FSM, bit-reader, and window position for a new stream
;           while preserving max_window_bits and max_decompressed_size.
; Inputs  : rdi = ws_inflate_ctx*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_inflate_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi

    lea rdi, [r12 + ws_inflate_ctx.br]
    call ws_br_init

    mov dword [r12 + ws_inflate_ctx.state], WS_INF_BLOCK_HDR
    mov dword [r12 + ws_inflate_ctx.bfinal], 0
    mov dword [r12 + ws_inflate_ctx.btype], 0
    mov dword [r12 + ws_inflate_ctx.stored_len], 0
    mov dword [r12 + ws_inflate_ctx.hlit], 0
    mov dword [r12 + ws_inflate_ctx.hdist], 0
    mov dword [r12 + ws_inflate_ctx.hclen], 0
    mov dword [r12 + ws_inflate_ctx.dyn_idx], 0
    mov dword [r12 + ws_inflate_ctx.rle_sym], 0
    mov dword [r12 + ws_inflate_ctx.rle_prev], 0
    mov dword [r12 + ws_inflate_ctx.match_len], 0
    mov dword [r12 + ws_inflate_ctx.match_dist], 0
    mov dword [r12 + ws_inflate_ctx.len_sym], 0
    mov dword [r12 + ws_inflate_ctx.dist_sym], 0
    mov qword [r12 + ws_inflate_ctx.win_pos], 0
    mov qword [r12 + ws_inflate_ctx.total_out], 0
    mov qword [r12 + ws_inflate_ctx.last_err], 0

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_inflate_set_limit(rdi=ctx*, rsi=max_decompressed_size) -> rax = AEGIS_OK
; Purpose : Configure anti-zip-bomb output limit (0 = unlimited / 2^62).
; Inputs  : rdi = ws_inflate_ctx*, rsi = max_decompressed_size
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_inflate_set_limit:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jnz .set
    mov rsi, 0x3FFFFFFFFFFFFFFF
.set:
    mov [rdi + ws_inflate_ctx.max_decompressed_size], rsi
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_inflate_feed(rdi=ctx*, rsi=in_ptr, rdx=in_len) -> rax = AEGIS_OK or err
; Purpose : Attach a new compressed input chunk to the inflate bit-reader.
; Inputs  : rdi = ws_inflate_ctx*, rsi = in_ptr, rdx = in_len
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (tail-call to ws_br_set_input)
; ----------------------------------------------------------------------------
ws_inflate_feed:
    test rdi, rdi
    jz .inval
    lea rdi, [rdi + ws_inflate_ctx.br]
    jmp ws_br_set_input
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; _reverse_bits(edi=code, esi=len) -> eax = bit-reversed code (len bits)
; Internal helper: reverse the lowest esi bits of edi.
; ----------------------------------------------------------------------------
_reverse_bits:
    xor eax, eax
    mov ecx, esi
    test ecx, ecx
    jz .done
.loop:
    shl eax, 1
    mov edx, edi
    and edx, 1
    or eax, edx
    shr edi, 1
    dec ecx
    jnz .loop
.done:
    ret

; ----------------------------------------------------------------------------
; ws_huff_build_table(rdi=tbl*, rsi=lens*, rdx=num_syms, rcx=allow_empty)
; Purpose : Build canonical Huffman table + 9-bit fast LUT from bit lengths.
; Inputs  : rdi = huff_table*, rsi = uint8_t* lens, edx = num_syms,
;           ecx = allow_empty (0 or 1)
; Return  : rax = AEGIS_OK or AEGIS_ERR_PROTOCOL / AEGIS_ERR_INVAL
; Clobbers: r8, r9, r10, r11
; Stack   : 32 bytes (offs[16] words)
; ----------------------------------------------------------------------------
ws_huff_build_table:
    FN_PROLOGUE 32              ; rbp = offsets[16] (32 bytes)
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    cmp edx, WS_DEFLATE_MAX_LITLENS
    ja .inval

    mov r12, rdi                ; tbl*
    mov r13, rsi                ; lens*
    mov r14d, edx               ; num_syms
    mov r15d, ecx               ; allow_empty

    ; Zero counts (32B) and fast_lut (2048B)
    lea rdi, [r12 + huff_table.counts]
    xor esi, esi
    mov edx, 32
    call aegis_memset

    lea rdi, [r12 + huff_table.fast_lut]
    xor esi, esi
    mov edx, 2048
    call aegis_memset

    ; Count code lengths 1..15
    xor ecx, ecx
    xor r8d, r8d                ; non-zero count
.count_loop:
    cmp ecx, r14d
    jae .count_done
    movzx eax, byte [r13 + rcx]
    cmp eax, WS_DEFLATE_MAX_BITS
    ja .proto_err
    test eax, eax
    jz .count_next
    inc word [r12 + huff_table.counts + rax * 2]
    inc r8d
.count_next:
    inc ecx
    jmp .count_loop

.count_done:
    test r8d, r8d
    jnz .check_kraft
    test r15d, r15d
    jnz .ok                     ; empty table allowed (e.g. literal-only dist)
    jmp .proto_err

.check_kraft:
    mov eax, 1                  ; left = 1
    mov ecx, 1
.kraft_loop:
    cmp ecx, WS_DEFLATE_MAX_BITS
    ja .kraft_ok
    shl eax, 1
    movzx edx, word [r12 + huff_table.counts + rcx * 2]
    sub eax, edx
    jl .proto_err               ; oversubscribed
    inc ecx
    jmp .kraft_loop

.kraft_ok:
    ; Compute offsets[1..15] in [rbp + len*2]
    mov word [rbp + 0], 0
    mov word [rbp + 2], 0
    mov ecx, 1
    xor eax, eax
.off_loop:
    cmp ecx, WS_DEFLATE_MAX_BITS
    jae .off_done
    movzx edx, word [r12 + huff_table.counts + rcx * 2]
    add eax, edx
    mov [rbp + rcx * 2 + 2], ax
    inc ecx
    jmp .off_loop

.off_done:
    ; Sort symbols into tbl->symbols
    xor ecx, ecx
.sort_loop:
    cmp ecx, r14d
    jae .sort_done
    movzx eax, byte [r13 + rcx]
    test eax, eax
    jz .sort_next
    movzx edx, word [rbp + rax * 2]
    mov [r12 + huff_table.symbols + rdx * 2], cx
    inc word [rbp + rax * 2]
.sort_next:
    inc ecx
    jmp .sort_loop

.sort_done:
    ; Populate 9-bit fast_lut for code lengths 1..9
    xor r8d, r8d                ; code = 0
    xor r9d, r9d                ; sym_idx = 0
    mov r10d, 1                 ; len = 1

.lut_len_loop:
    cmp r10d, WS_DEFLATE_FAST_BITS
    ja .ok
    movzx r11d, word [r12 + huff_table.counts + r10 * 2]
    xor ebx, ebx                ; k = 0
.lut_sym_loop:
    cmp ebx, r11d
    jae .lut_next_len
    movzx r13d, word [r12 + huff_table.symbols + r9 * 2]
    inc r9d

    ; entry = sym | (len << 16)
    mov r14d, r10d
    shl r14d, 16
    or r14d, r13d

    ; reverse len bits of code (r8d)
    mov edi, r8d
    mov esi, r10d
    call _reverse_bits          ; eax = rev

    ; step = 1 << len
    mov ecx, r10d
    mov edx, 1
    shl edx, cl

.lut_fill:
    cmp eax, WS_DEFLATE_FAST_SIZE
    jae .lut_fill_done
    mov [r12 + huff_table.fast_lut + rax * 4], r14d
    add eax, edx
    jmp .lut_fill

.lut_fill_done:
    inc r8d                     ; code++
    inc ebx
    jmp .lut_sym_loop

.lut_next_len:
    shl r8d, 1                  ; code <<= 1
    inc r10d
    jmp .lut_len_loop

.ok:
    xor eax, eax
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _huff_decode_sym(rdi=br*, rsi=tbl*, rdx=sym_out*) -> rax = status
; Internal: Decode one Huffman symbol atomically (AEGIS_ERR_AGAIN if short).
; ----------------------------------------------------------------------------
_huff_decode_sym:
    FN_PROLOGUE 0
    mov r12, rdi                ; br*
    mov r13, rsi                ; tbl*
    mov r14, rdx                ; sym_out*

    ; Ensure at least 9 bits if available
    mov eax, [r12 + ws_bit_reader.bit_cnt]
    cmp eax, WS_DEFLATE_FAST_BITS
    jae .try_fast
    mov rdi, r12
    mov esi, WS_DEFLATE_FAST_BITS
    call ws_br_fill             ; ignore AEGIS_ERR_AGAIN; check bit_cnt below

.try_fast:
    mov r8d, [r12 + ws_bit_reader.bit_cnt]
    test r8d, r8d
    jz .again

    mov rax, [r12 + ws_bit_reader.bit_buf]
    and eax, WS_DEFLATE_FAST_MASK
    mov ecx, [r13 + huff_table.fast_lut + rax * 4]
    mov edx, ecx
    shr edx, 16                 ; len
    test edx, edx
    jz .slow_path

    ; Found in fast_lut: check if we actually have >= len bits
    cmp edx, r8d
    ja .again

    and ecx, 0xFFFF
    mov [r14], ecx
    mov ecx, edx
    shr qword [r12 + ws_bit_reader.bit_buf], cl
    sub [r12 + ws_bit_reader.bit_cnt], edx
    xor eax, eax
    FN_EPILOGUE 0

.slow_path:
    ; Fill up to 15 bits if available
    mov eax, [r12 + ws_bit_reader.bit_cnt]
    cmp eax, WS_DEFLATE_MAX_BITS
    jae .slow_decode
    mov rdi, r12
    mov esi, WS_DEFLATE_MAX_BITS
    call ws_br_fill             ; ignore error, check bit_cnt per step

.slow_decode:
    mov r8d, [r12 + ws_bit_reader.bit_cnt]
    mov r9, [r12 + ws_bit_reader.bit_buf]
    xor eax, eax                ; code = 0
    xor ebx, ebx                ; first = 0
    xor r10d, r10d              ; index = 0
    mov ecx, 1                  ; len = 1

.slow_loop:
    cmp ecx, WS_DEFLATE_MAX_BITS
    ja .proto_err
    cmp ecx, r8d
    ja .again                   ; need more bits (none consumed!)

    ; code = (code << 1) | (bit_buf & 1)
    shl eax, 1
    mov edx, r9d
    and edx, 1
    or eax, edx
    shr r9, 1

    movzx r11d, word [r13 + huff_table.counts + rcx * 2]
    mov edx, eax
    sub edx, ebx                ; code - first
    cmp edx, r11d
    jb .slow_found

    add r10d, r11d              ; index += count
    add ebx, r11d               ; first += count
    shl ebx, 1                  ; first <<= 1
    inc ecx
    jmp .slow_loop

.slow_found:
    add r10d, edx
    movzx eax, word [r13 + huff_table.symbols + r10 * 2]
    mov [r14], eax
    mov [r12 + ws_bit_reader.bit_buf], r9
    sub [r12 + ws_bit_reader.bit_cnt], ecx
    xor eax, eax
    FN_EPILOGUE 0

.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _build_fixed_tables(rdi=ctx*) -> rax = AEGIS_OK or err
; Internal: Populate ctx->lit_table and ctx->dist_table with RFC 1951 fixed
;           Huffman lengths.
; ----------------------------------------------------------------------------
_build_fixed_tables:
    FN_PROLOGUE 0
    mov r12, rdi
    lea r8, [r12 + ws_inflate_ctx.code_lens]

    ; 0..143 => 8
    xor ecx, ecx
.f0:
    cmp ecx, 144
    jae .f1
    mov byte [r8 + rcx], 8
    inc ecx
    jmp .f0
.f1:
    ; 144..255 => 9
    cmp ecx, 256
    jae .f2
    mov byte [r8 + rcx], 9
    inc ecx
    jmp .f1
.f2:
    ; 256..279 => 7
    cmp ecx, 280
    jae .f3
    mov byte [r8 + rcx], 7
    inc ecx
    jmp .f2
.f3:
    ; 280..287 => 8
    cmp ecx, 288
    jae .f_dist
    mov byte [r8 + rcx], 8
    inc ecx
    jmp .f3

.f_dist:
    ; dist 0..31 => 5
    xor ecx, ecx
.fd:
    cmp ecx, 32
    jae .f_build
    mov byte [r8 + 288 + rcx], 5
    inc ecx
    jmp .fd

.f_build:
    lea rdi, [r12 + ws_inflate_ctx.lit_table]
    lea rsi, [r12 + ws_inflate_ctx.code_lens]
    mov edx, 288
    xor ecx, ecx
    call ws_huff_build_table
    test rax, rax
    jnz .fail

    lea rdi, [r12 + ws_inflate_ctx.dist_table]
    lea rsi, [r12 + ws_inflate_ctx.code_lens + 288]
    mov edx, 32
    xor ecx, ecx
    call ws_huff_build_table
.fail:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_inflate_drain(rdi=ctx*, rsi=out_ptr, rdx=out_cap, rcx=out_written*)
; Purpose : Run the inflate state machine against the attached input chunk.
; Inputs  : rdi = ws_inflate_ctx*, rsi = out_ptr, rdx = out_cap,
;           rcx = size_t* out_written
; Return  : rax = AEGIS_OK (stream finished, BFINAL done),
;                 AEGIS_ERR_AGAIN (need more input),
;                 AEGIS_ERR_OVERFLOW (output buffer full),
;                 AEGIS_ERR_TOO_LARGE (exceeded max_decompressed_size),
;                 AEGIS_ERR_PROTOCOL (corrupt DEFLATE stream),
;                 AEGIS_ERR_INVAL (bad arguments)
; Clobbers: r8, r9, r10, r11
; Stack   : 32 bytes (local scratch for read_bits / read_bytes)
; ----------------------------------------------------------------------------
ws_inflate_drain:
    FN_PROLOGUE 32              ; [rbp+0]: qword tmp, [rbp+8]: dword sym
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    mov qword [rcx], 0
    test rdx, rdx
    jz .check_out_ptr_ok
    test rsi, rsi
    jz .inval
.check_out_ptr_ok:

    mov r12, rdi                ; ctx*
    mov r13, rsi                ; out_ptr
    mov r14, rdx                ; out_cap
    mov r15, rcx                ; out_written*
    xor ebx, ebx                ; out_pos = 0

.fsm_loop:
    mov eax, [r12 + ws_inflate_ctx.state]
    cmp eax, WS_INF_DONE
    je .ret_ok
    cmp eax, WS_INF_ERROR
    je .ret_sticky_err

    cmp eax, WS_INF_BLOCK_HDR
    je .st_block_hdr
    cmp eax, WS_INF_STORED_LEN
    je .st_stored_len
    cmp eax, WS_INF_STORED_DATA
    je .st_stored_data
    cmp eax, WS_INF_DYN_HDR
    je .st_dyn_hdr
    cmp eax, WS_INF_DYN_CLENS
    je .st_dyn_clens
    cmp eax, WS_INF_DYN_TREE_SYM
    je .st_dyn_tree_sym
    cmp eax, WS_INF_DYN_TREE_EXTRA
    je .st_dyn_tree_extra
    cmp eax, WS_INF_SYMBOL
    je .st_symbol
    cmp eax, WS_INF_LEN_EXTRA
    je .st_len_extra
    cmp eax, WS_INF_DIST_SYM
    je .st_dist_sym
    cmp eax, WS_INF_DIST_EXTRA
    je .st_dist_extra
    cmp eax, WS_INF_COPY_MATCH
    je .st_copy_match
    jmp .ret_proto

; --- WS_INF_BLOCK_HDR ---
.st_block_hdr:
    lea rdi, [r12 + ws_inflate_ctx.br]
    mov esi, 3
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 0]
    mov edx, eax
    and edx, 1
    mov [r12 + ws_inflate_ctx.bfinal], edx
    shr eax, 1
    and eax, 3
    mov [r12 + ws_inflate_ctx.btype], eax

    cmp eax, WS_DEFLATE_BTYPE_STORED
    je .hdr_stored
    cmp eax, WS_DEFLATE_BTYPE_FIXED
    je .hdr_fixed
    cmp eax, WS_DEFLATE_BTYPE_DYNAMIC
    je .hdr_dyn
    jmp .ret_proto              ; BTYPE=3 is reserved/invalid

.hdr_stored:
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_STORED_LEN
    jmp .fsm_loop

.hdr_fixed:
    mov rdi, r12
    call _build_fixed_tables
    test rax, rax
    jnz .ret_err
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_SYMBOL
    jmp .fsm_loop

.hdr_dyn:
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DYN_HDR
    jmp .fsm_loop

; --- WS_INF_STORED_LEN ---
.st_stored_len:
    lea rdi, [r12 + ws_inflate_ctx.br]
    call ws_br_align_byte
    lea rdi, [r12 + ws_inflate_ctx.br]
    mov esi, 32
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 0]
    mov edx, eax
    and eax, 0xFFFF             ; LEN
    shr edx, 16                 ; NLEN
    xor edx, eax
    cmp edx, 0xFFFF
    jne .ret_proto

    mov [r12 + ws_inflate_ctx.stored_len], eax
    test eax, eax
    jnz .stored_has_data
    cmp dword [r12 + ws_inflate_ctx.bfinal], 0
    jne .mark_done
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_BLOCK_HDR
    jmp .fsm_loop
.stored_has_data:
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_STORED_DATA
    jmp .fsm_loop

; --- WS_INF_STORED_DATA ---
.st_stored_data:
    mov r8d, [r12 + ws_inflate_ctx.stored_len]
    test r8d, r8d
    jz .stored_done

    ; Check zip-bomb limit
    mov r9, [r12 + ws_inflate_ctx.max_decompressed_size]
    sub r9, [r12 + ws_inflate_ctx.total_out]
    jbe .ret_too_large

    ; Check output capacity
    mov r10, r14
    sub r10, rbx
    jz .ret_overflow

    ; chunk = min(stored_len, remaining_limit, remaining_out)
    mov r11d, r8d
    cmp r11, r9
    jbe .s_c1
    mov r11, r9
.s_c1:
    cmp r11, r10
    jbe .s_c2
    mov r11, r10
.s_c2:
    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rsi, [r13 + rbx]
    mov rdx, r11
    lea rcx, [rbp + 0]
    call ws_br_read_bytes
    mov r8, [rbp + 0]           ; actual bytes read
    test r8, r8
    jz .ret_again_check

    ; Update sliding window with the r8 bytes written at r13 + rbx
    xor ecx, ecx
    mov r9, [r12 + ws_inflate_ctx.win_pos]
    mov r10d, [r12 + ws_inflate_ctx.window_mask]
.s_win_loop:
    cmp rcx, r8
    jae .s_win_done
    lea r11, [r13 + rbx]
    mov al, [r11 + rcx]
    mov r11, r9
    and r11, r10
    add r11, r12
    mov [r11 + ws_inflate_ctx.window], al
    inc r9
    inc rcx
    jmp .s_win_loop

.s_win_done:
    mov [r12 + ws_inflate_ctx.win_pos], r9
    add [r12 + ws_inflate_ctx.total_out], r8
    add rbx, r8
    sub [r12 + ws_inflate_ctx.stored_len], r8d
    cmp dword [r12 + ws_inflate_ctx.stored_len], 0
    jnz .st_stored_data

.stored_done:
    cmp dword [r12 + ws_inflate_ctx.bfinal], 0
    jne .mark_done
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_BLOCK_HDR
    jmp .fsm_loop

.ret_again_check:
    test rax, rax
    jnz .ret_err
    jmp .st_stored_data

; --- WS_INF_DYN_HDR ---
.st_dyn_hdr:
    lea rdi, [r12 + ws_inflate_ctx.br]
    mov esi, 14
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 0]
    mov edx, eax
    and edx, 31
    add edx, 257                ; HLIT = 257..288
    cmp edx, 286
    ja .ret_proto
    mov [r12 + ws_inflate_ctx.hlit], edx

    shr eax, 5
    mov edx, eax
    and edx, 31
    add edx, 1                  ; HDIST = 1..32
    mov [r12 + ws_inflate_ctx.hdist], edx

    shr eax, 5
    and eax, 15
    add eax, 4                  ; HCLEN = 4..19
    mov [r12 + ws_inflate_ctx.hclen], eax

    ; Clear clen_lens (20B) and code_lens (320B)
    lea rdi, [r12 + ws_inflate_ctx.clen_lens]
    xor esi, esi
    mov edx, 20
    call aegis_memset

    lea rdi, [r12 + ws_inflate_ctx.code_lens]
    xor esi, esi
    mov edx, 320
    call aegis_memset

    mov dword [r12 + ws_inflate_ctx.dyn_idx], 0
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DYN_CLENS
    jmp .fsm_loop

; --- WS_INF_DYN_CLENS ---
.st_dyn_clens:
    mov eax, [r12 + ws_inflate_ctx.dyn_idx]
    cmp eax, [r12 + ws_inflate_ctx.hclen]
    jae .clens_done

    lea rdi, [r12 + ws_inflate_ctx.br]
    mov esi, 3
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err

    mov ecx, [r12 + ws_inflate_ctx.dyn_idx]
    lea r8, [rel ws_clen_order]
    movzx edx, byte [r8 + rcx]
    mov al, byte [rbp + 0]
    mov [r12 + ws_inflate_ctx.clen_lens + rdx], al
    inc ecx
    mov [r12 + ws_inflate_ctx.dyn_idx], ecx
    jmp .st_dyn_clens

.clens_done:
    lea rdi, [r12 + ws_inflate_ctx.clen_table]
    lea rsi, [r12 + ws_inflate_ctx.clen_lens]
    mov edx, WS_DEFLATE_MAX_CLENS
    xor ecx, ecx
    call ws_huff_build_table
    test rax, rax
    jnz .ret_err

    mov dword [r12 + ws_inflate_ctx.dyn_idx], 0
    mov dword [r12 + ws_inflate_ctx.rle_prev], 0
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DYN_TREE_SYM
    jmp .fsm_loop

; --- WS_INF_DYN_TREE_SYM ---
.st_dyn_tree_sym:
    mov eax, [r12 + ws_inflate_ctx.hlit]
    add eax, [r12 + ws_inflate_ctx.hdist]
    cmp [r12 + ws_inflate_ctx.dyn_idx], eax
    jae .dyn_trees_done

    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rsi, [r12 + ws_inflate_ctx.clen_table]
    lea rdx, [rbp + 8]
    call _huff_decode_sym
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 8]
    cmp eax, 16
    jae .dyn_rle

    ; Literal code length 0..15
    mov ecx, [r12 + ws_inflate_ctx.dyn_idx]
    mov [r12 + ws_inflate_ctx.code_lens + rcx], al
    mov [r12 + ws_inflate_ctx.rle_prev], eax
    inc ecx
    mov [r12 + ws_inflate_ctx.dyn_idx], ecx
    jmp .st_dyn_tree_sym

.dyn_rle:
    cmp eax, 16
    jne .dyn_rle_ok
    cmp dword [r12 + ws_inflate_ctx.dyn_idx], 0
    je .ret_proto               ; cannot repeat previous before index 0
.dyn_rle_ok:
    mov [r12 + ws_inflate_ctx.rle_sym], eax
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DYN_TREE_EXTRA
    jmp .st_dyn_tree_extra

.dyn_trees_done:
    lea rdi, [r12 + ws_inflate_ctx.lit_table]
    lea rsi, [r12 + ws_inflate_ctx.code_lens]
    mov edx, [r12 + ws_inflate_ctx.hlit]
    xor ecx, ecx
    call ws_huff_build_table
    test rax, rax
    jnz .ret_err

    lea rdi, [r12 + ws_inflate_ctx.dist_table]
    mov eax, [r12 + ws_inflate_ctx.hlit]
    lea rsi, [r12 + ws_inflate_ctx.code_lens + rax]
    mov edx, [r12 + ws_inflate_ctx.hdist]
    mov ecx, 1                  ; allow empty distance tree
    call ws_huff_build_table
    test rax, rax
    jnz .ret_err

    mov dword [r12 + ws_inflate_ctx.state], WS_INF_SYMBOL
    jmp .fsm_loop

; --- WS_INF_DYN_TREE_EXTRA ---
.st_dyn_tree_extra:
    mov eax, [r12 + ws_inflate_ctx.rle_sym]
    cmp eax, 16
    je .rle_16
    cmp eax, 17
    je .rle_17
    cmp eax, 18
    je .rle_18
    jmp .ret_proto

.rle_16:
    mov esi, 2
    jmp .rle_read
.rle_17:
    mov esi, 3
    jmp .rle_read
.rle_18:
    mov esi, 7

.rle_read:
    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 0]
    mov ecx, [r12 + ws_inflate_ctx.rle_sym]
    cmp ecx, 16
    je .rle_calc_16
    cmp ecx, 17
    je .rle_calc_17
    ; 18: 11..138 zeros
    add eax, 11
    xor edx, edx
    jmp .rle_apply
.rle_calc_16:
    add eax, 3
    mov edx, [r12 + ws_inflate_ctx.rle_prev]
    jmp .rle_apply
.rle_calc_17:
    add eax, 3
    xor edx, edx

.rle_apply:
    mov r8d, [r12 + ws_inflate_ctx.dyn_idx]
    mov r9d, r8d
    add r9d, eax
    mov r10d, [r12 + ws_inflate_ctx.hlit]
    add r10d, [r12 + ws_inflate_ctx.hdist]
    cmp r9d, r10d
    ja .ret_proto

.rle_fill:
    cmp r8d, r9d
    jae .rle_done
    mov [r12 + ws_inflate_ctx.code_lens + r8], dl
    inc r8d
    jmp .rle_fill

.rle_done:
    mov [r12 + ws_inflate_ctx.dyn_idx], r9d
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DYN_TREE_SYM
    jmp .st_dyn_tree_sym

; --- WS_INF_SYMBOL ---
.st_symbol:
    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rsi, [r12 + ws_inflate_ctx.lit_table]
    lea rdx, [rbp + 8]
    call _huff_decode_sym
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 8]
    cmp eax, 256
    jb .sym_literal
    je .sym_eob

    cmp eax, 285
    ja .ret_proto
    mov [r12 + ws_inflate_ctx.len_sym], eax
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_LEN_EXTRA
    jmp .st_len_extra

.sym_literal:
    ; Enforce zip-bomb limit & output capacity
    mov r8, [r12 + ws_inflate_ctx.total_out]
    cmp r8, [r12 + ws_inflate_ctx.max_decompressed_size]
    jae .ret_too_large
    cmp rbx, r14
    jae .sym_lit_overflow

    mov [r13 + rbx], al
    inc rbx
    inc r8
    mov [r12 + ws_inflate_ctx.total_out], r8

    mov r9, [r12 + ws_inflate_ctx.win_pos]
    mov r10d, [r12 + ws_inflate_ctx.window_mask]
    mov r11, r9
    and r11, r10
    mov [r12 + ws_inflate_ctx.window + r11], al
    inc r9
    mov [r12 + ws_inflate_ctx.win_pos], r9
    jmp .st_symbol

.sym_lit_overflow:
    ; Save as 1-byte copy? Wait: we already consumed the literal's bits!
    ; Set match_len=1, match_dist=0 (special: emit rle_prev byte) -> even simpler:
    ; write into window first, then set match_len=1, match_dist=1? No! Writing to
    ; window and setting match_len=1, match_dist=1 would copy the byte we just wrote!
    ; Actually, if we put it in window at win_pos, then win_pos++:
    ; Wait: if we don't increment win_pos, we can't use match_dist=1.
    ; Let's check: if out_pos >= out_cap, we shouldn't have decoded!
    ; Wait: if we check out_pos >= out_cap BEFORE decoding, what about EOB?
    ; If we save literal in rle_prev and use a 1-byte pending flag, or even simpler:
    ; put it in window, win_pos++, and return AEGIS_ERR_OVERFLOW? No, then caller
    ; wouldn't get that byte in out_ptr!
    ; So: store al in r12->rle_prev, match_len = 1, match_dist = 0 (meaning literal!),
    ; state = WS_INF_COPY_MATCH, and return AEGIS_ERR_OVERFLOW!
    mov [r12 + ws_inflate_ctx.rle_prev], eax
    mov dword [r12 + ws_inflate_ctx.match_len], 1
    mov dword [r12 + ws_inflate_ctx.match_dist], 0
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_COPY_MATCH
    jmp .ret_overflow

.sym_eob:
    cmp dword [r12 + ws_inflate_ctx.bfinal], 0
    jne .mark_done
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_BLOCK_HDR
    jmp .fsm_loop

; --- WS_INF_LEN_EXTRA ---
.st_len_extra:
    mov ecx, [r12 + ws_inflate_ctx.len_sym]
    sub ecx, 257
    lea r8, [rel ws_len_extra]
    movzx esi, byte [r8 + rcx]
    test esi, esi
    jz .len_no_extra

    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err
    mov eax, [rbp + 0]
    jmp .len_add_base

.len_no_extra:
    xor eax, eax

.len_add_base:
    mov ecx, [r12 + ws_inflate_ctx.len_sym]
    sub ecx, 257
    lea r8, [rel ws_len_base]
    movzx edx, word [r8 + rcx * 2]
    add eax, edx
    mov [r12 + ws_inflate_ctx.match_len], eax
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DIST_SYM

; --- WS_INF_DIST_SYM ---
.st_dist_sym:
    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rsi, [r12 + ws_inflate_ctx.dist_table]
    lea rdx, [rbp + 8]
    call _huff_decode_sym
    test rax, rax
    jnz .ret_err

    mov eax, [rbp + 8]
    cmp eax, 30
    jae .ret_proto
    mov [r12 + ws_inflate_ctx.dist_sym], eax
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DIST_EXTRA

; --- WS_INF_DIST_EXTRA ---
.st_dist_extra:
    mov ecx, [r12 + ws_inflate_ctx.dist_sym]
    lea r8, [rel ws_dist_extra]
    movzx esi, byte [r8 + rcx]
    test esi, esi
    jz .dist_no_extra

    lea rdi, [r12 + ws_inflate_ctx.br]
    lea rdx, [rbp + 0]
    call ws_br_read_bits
    test rax, rax
    jnz .ret_err
    mov eax, [rbp + 0]
    jmp .dist_add_base

.dist_no_extra:
    xor eax, eax

.dist_add_base:
    mov ecx, [r12 + ws_inflate_ctx.dist_sym]
    lea r8, [rel ws_dist_base]
    movzx edx, word [r8 + rcx * 2]
    add eax, edx
    test eax, eax
    jz .ret_proto

    ; Validate distance <= win_pos and distance <= window_size
    mov r8d, [r12 + ws_inflate_ctx.window_mask]
    inc r8d
    cmp eax, r8d
    ja .ret_proto
    mov r9, [r12 + ws_inflate_ctx.win_pos]
    mov ecx, eax
    cmp rcx, r9
    ja .ret_proto

    mov [r12 + ws_inflate_ctx.match_dist], eax
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_COPY_MATCH

; --- WS_INF_COPY_MATCH ---
.st_copy_match:
    mov ecx, [r12 + ws_inflate_ctx.match_len]
    mov edx, [r12 + ws_inflate_ctx.match_dist]
    mov r8, [r12 + ws_inflate_ctx.win_pos]
    mov r9d, [r12 + ws_inflate_ctx.window_mask]
    mov r10, [r12 + ws_inflate_ctx.total_out]
    mov r11, [r12 + ws_inflate_ctx.max_decompressed_size]

    test edx, edx
    jz .copy_pending_lit

.copy_loop:
    test ecx, ecx
    jz .copy_done
    cmp r10, r11
    jae .copy_too_large
    cmp rbx, r14
    jae .copy_overflow

    ; src_idx = (win_pos - match_dist) & window_mask
    mov rax, r8
    sub rax, rdx
    and rax, r9
    mov al, [r12 + ws_inflate_ctx.window + rax]

    ; dst_idx = win_pos & window_mask
    mov rdi, r8
    and rdi, r9
    mov [r12 + ws_inflate_ctx.window + rdi], al
    mov [r13 + rbx], al

    inc r8
    inc rbx
    inc r10
    dec ecx
    jmp .copy_loop

.copy_pending_lit:
    cmp r10, r11
    jae .copy_too_large
    cmp rbx, r14
    jae .copy_overflow
    mov al, byte [r12 + ws_inflate_ctx.rle_prev]
    mov rdi, r8
    and rdi, r9
    mov [r12 + ws_inflate_ctx.window + rdi], al
    mov [r13 + rbx], al
    inc r8
    inc rbx
    inc r10
    xor ecx, ecx

.copy_done:
    mov [r12 + ws_inflate_ctx.win_pos], r8
    mov [r12 + ws_inflate_ctx.total_out], r10
    mov dword [r12 + ws_inflate_ctx.match_len], 0
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_SYMBOL
    jmp .st_symbol

.copy_too_large:
    mov [r12 + ws_inflate_ctx.win_pos], r8
    mov [r12 + ws_inflate_ctx.total_out], r10
    mov [r12 + ws_inflate_ctx.match_len], ecx
    jmp .ret_too_large

.copy_overflow:
    mov [r12 + ws_inflate_ctx.win_pos], r8
    mov [r12 + ws_inflate_ctx.total_out], r10
    mov [r12 + ws_inflate_ctx.match_len], ecx
    jmp .ret_overflow

.mark_done:
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_DONE

.ret_ok:
    mov [r15], rbx
    xor eax, eax
    FN_EPILOGUE 32

.ret_overflow:
    mov [r15], rbx
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 32

.ret_too_large:
    mov [r15], rbx
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_ERROR
    mov qword [r12 + ws_inflate_ctx.last_err], AEGIS_ERR_TOO_LARGE
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 32

.ret_proto:
    mov rax, AEGIS_ERR_PROTOCOL
.ret_err:
    mov [r15], rbx
    cmp rax, AEGIS_ERR_AGAIN
    je .ret_done_no_sticky
    mov dword [r12 + ws_inflate_ctx.state], WS_INF_ERROR
    mov [r12 + ws_inflate_ctx.last_err], rax
.ret_done_no_sticky:
    FN_EPILOGUE 32

.ret_sticky_err:
    mov [r15], rbx
    mov rax, [r12 + ws_inflate_ctx.last_err]
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; ws_inflate_step(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                 r8=out_cap, r9=out_written*) -> rax = status
; Purpose : Feed an input chunk and drain decompressed output in one call.
; Inputs  : rdi = ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = size_t* out_written
; Return  : rax = AEGIS_OK, AEGIS_ERR_AGAIN, AEGIS_ERR_OVERFLOW, or error
; Clobbers: r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_inflate_step:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rcx
    mov r14, r8
    mov r15, r9

    call ws_inflate_feed
    test rax, rax
    jnz .fail

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    call ws_inflate_drain
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_inflate_oneshot(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                    r8=out_cap, r9=out_written*) -> rax = status
; Purpose : Reset ctx and decompress a complete DEFLATE stream in one call.
; Inputs  : rdi = ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = size_t* out_written
; Return  : rax = AEGIS_OK or negative error code
; Clobbers: r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_inflate_oneshot:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8
    push r9
    sub rsp, 8                  ; maintain 16-byte stack alignment

    call ws_inflate_reset
    test rax, rax
    jnz .fail_pop

    add rsp, 8
    pop r9
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, rbx
    call ws_inflate_step
    FN_EPILOGUE 0

.fail_pop:
    add rsp, 8
    pop r9
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
