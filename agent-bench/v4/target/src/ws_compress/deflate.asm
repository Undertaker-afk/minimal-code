; ============================================================================
; src/ws_compress/deflate.asm — Streaming RFC 1951 DEFLATE Compressor
; ============================================================================
; Implements RFC 1951 Deflate:
;   - Hash-chain LZ77 matcher (hash3, configurable chain depth & lazy match)
;   - Level 0 (stored), Level 1..3 (greedy), Level 4..9 (lazy matching)
;   - Stored (BTYPE=00), Fixed Huffman (BTYPE=01), Dynamic Huffman (BTYPE=10)
;   - Length-limited canonical Huffman encoder with Kraft-excess balancing
;   - RLE code-length compression (symbols 16, 17, 18)
;   - Z_NO_FLUSH (0), Z_SYNC_FLUSH (2 -> 0x00 0x00 0xFF 0xFF), Z_FINISH (4)
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "ws_compress.inc"

extern aegis_memset
extern aegis_memcpy
extern ws_bw_init
extern ws_bw_set_output
extern ws_bw_write_bits
extern ws_bw_align_byte
extern ws_bw_write_bytes
extern ws_bw_flush
extern ws_bw_bytes_written

section .rodata
align 16
ws_def_clen_order:
    db 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15, 0

align 16
ws_def_len_base:
    dw 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31
    dw 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258, 0

align 16
ws_def_len_extra:
    db 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2
    db 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0, 0

align 16
ws_def_dist_base:
    dw 1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193
    dw 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577

align 16
ws_def_dist_extra:
    db 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6
    db 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13

; Tuning table per level 0..9: max_chain, good_match, nice_match
align 16
ws_def_level_cfg:
    dd 0,    0,   0             ; level 0: stored
    dd 4,    4,   8             ; level 1: fast
    dd 8,    4,  16             ; level 2
    dd 16,   8,  32             ; level 3
    dd 32,   8,  64             ; level 4
    dd 64,  16, 128             ; level 5
    dd 128, 32, 258             ; level 6 (default)
    dd 256, 32, 258             ; level 7
    dd 512, 64, 258             ; level 8
    dd 1024, 64, 258            ; level 9

section .text
global ws_deflate_init
global ws_deflate_reset
global ws_deflate_compress
global ws_deflate_oneshot

; ----------------------------------------------------------------------------
; ws_deflate_init(rdi=ctx*, rsi=level, rdx=max_window_bits) -> rax = status
; Purpose : Initialize a ws_deflate_ctx with compression level (0..9) and
;           window bits (8..15).
; Inputs  : rdi = ws_deflate_ctx*, esi = level (-1 => 6, 0..9),
;           edx = max_window_bits (0 => 15, 8..15)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_deflate_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi

    cmp esi, -1
    jne .chk_lvl
    mov esi, 6
.chk_lvl:
    cmp esi, 9
    ja .inval
    mov [r12 + ws_deflate_ctx.level], esi

    lea r8, [rel ws_def_level_cfg]
    imul eax, esi, 12
    mov ecx, [r8 + rax + 0]
    mov [r12 + ws_deflate_ctx.max_chain], ecx
    mov ecx, [r8 + rax + 4]
    mov [r12 + ws_deflate_ctx.good_match], ecx
    mov ecx, [r8 + rax + 8]
    mov [r12 + ws_deflate_ctx.nice_match], ecx

    test edx, edx
    jnz .chk_wb
    mov edx, WS_DEFLATE_MAX_WINDOW_BITS
.chk_wb:
    cmp edx, WS_DEFLATE_MIN_WINDOW_BITS
    jb .inval
    cmp edx, WS_DEFLATE_MAX_WINDOW_BITS
    ja .inval

    mov [r12 + ws_deflate_ctx.max_window_bits], edx
    mov ecx, edx
    mov eax, 1
    shl eax, cl
    mov [r12 + ws_deflate_ctx.win_size], eax
    dec eax
    mov [r12 + ws_deflate_ctx.window_mask], eax

    mov rdi, r12
    call ws_deflate_reset
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_deflate_reset(rdi=ctx*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Reset LZ77 window, hash table, and bit-writer for a new stream.
; Inputs  : rdi = ws_deflate_ctx*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_deflate_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi

    lea rdi, [r12 + ws_deflate_ctx.bw]
    call ws_bw_init

    xor eax, eax
    mov [r12 + ws_deflate_ctx.str_start], eax
    mov [r12 + ws_deflate_ctx.lookahead], eax
    mov [r12 + ws_deflate_ctx.block_start], eax
    mov [r12 + ws_deflate_ctx.prev_avail], eax
    mov [r12 + ws_deflate_ctx.prev_len], eax
    mov [r12 + ws_deflate_ctx.prev_dist], eax
    mov [r12 + ws_deflate_ctx.lz_count], eax
    mov [r12 + ws_deflate_ctx.total_in], rax
    mov [r12 + ws_deflate_ctx.total_out], rax

    ; Clear hash heads to WS_DEFLATE_NIL_POS (0xFFFFFFFF)
    lea rdi, [r12 + ws_deflate_ctx.head]
    mov esi, 0xFF
    mov edx, WS_DEFLATE_HASH_SIZE * 4
    call aegis_memset

    ; Clear frequencies
    lea rdi, [r12 + ws_deflate_ctx.lit_freqs]
    xor esi, esi
    mov edx, 288 * 4
    call aegis_memset

    lea rdi, [r12 + ws_deflate_ctx.dist_freqs]
    xor esi, esi
    mov edx, 32 * 4
    call aegis_memset

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _def_reverse_bits(edi=code, esi=len) -> eax = bit-reversed code
; ----------------------------------------------------------------------------
_def_reverse_bits:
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
; _def_gen_codes(rdi=codes_out*, rsi=lens*, rdx=num_syms)
; Internal: Generate canonical bit-reversed Huffman codes from bit lengths.
; ----------------------------------------------------------------------------
_def_gen_codes:
    FN_PROLOGUE 64              ; [rbp+0..31]: counts[16], [rbp+32..63]: next_code[16]
    mov r12, rdi                ; codes_out* (u16)
    mov r13, rsi                ; lens* (u8)
    mov r14d, edx               ; num_syms

    ; Zero counts[16]
    xor eax, eax
    xor ecx, ecx
.z_loop:
    cmp ecx, 16
    jae .z_done
    mov word [rbp + rcx * 2], ax
    inc ecx
    jmp .z_loop
.z_done:

    ; Count bit lengths
    xor ecx, ecx
.c_loop:
    cmp ecx, r14d
    jae .c_done
    movzx eax, byte [r13 + rcx]
    test eax, eax
    jz .c_next
    inc word [rbp + rax * 2]
.c_next:
    inc ecx
    jmp .c_loop
.c_done:

    ; Compute next_code[1..15]
    xor eax, eax                ; code = 0
    mov word [rbp + 32], 0
    mov ecx, 1
.nc_loop:
    cmp ecx, 15
    ja .nc_done
    movzx edx, word [rbp + rcx * 2 - 2]
    add eax, edx
    shl eax, 1
    mov [rbp + 32 + rcx * 2], ax
    inc ecx
    jmp .nc_loop
.nc_done:

    ; Assign bit-reversed codes
    xor ebx, ebx
.assign_loop:
    cmp ebx, r14d
    jae .assign_done
    movzx esi, byte [r13 + rbx]
    test esi, esi
    jnz .has_len
    mov word [r12 + rbx * 2], 0
    jmp .assign_next
.has_len:
    movzx edi, word [rbp + 32 + rsi * 2]
    inc word [rbp + 32 + rsi * 2]
    call _def_reverse_bits
    mov [r12 + rbx * 2], ax
.assign_next:
    inc ebx
    jmp .assign_loop
.assign_done:
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; _def_build_tree(rdi=freqs*, rsi=lens_out*, rdx=num_syms, rcx=max_bits)
; Internal: Build length-limited Huffman code lengths from symbol frequencies.
;           Uses sorted frequencies + 2-queue tree + Kraft excess balancing.
; Stack   : Uses 4608 bytes for tree nodes (576 * 8):
;           [rbp+0]     : active_sym[288] (u16, 576B)
;           [rbp+576]   : active_freq[288] (u32, 1152B)
;           [rbp+1728]  : parent[576] (i16, 1152B)
;           [rbp+2880]  : depth[576] (u16, 1152B)
;           [rbp+4032]  : weight[576] (u64, 4608B) -> total 8640B (8640 % 16 == 0)
; ----------------------------------------------------------------------------
_def_build_tree:
    FN_PROLOGUE 8640
    mov r12, rdi                ; freqs* (u32)
    mov r13, rsi                ; lens_out* (u8)
    mov r14d, edx               ; num_syms
    mov r15d, ecx               ; max_bits

    ; Zero lens_out
    mov rdi, r13
    xor esi, esi
    mov edx, r14d
    call aegis_memset

    ; Collect symbols with freq > 0 into active_sym / active_freq
    xor ebx, ebx                ; n_active = 0
    xor ecx, ecx
.collect:
    cmp ecx, r14d
    jae .collect_done
    mov eax, [r12 + rcx * 4]
    test eax, eax
    jz .collect_next
    mov [rbp + rbx * 2], cx
    mov [rbp + 576 + rbx * 4], eax
    inc ebx
.collect_next:
    inc ecx
    jmp .collect

.collect_done:
    test ebx, ebx
    jz .done                    ; 0 symbols => all lengths 0
    cmp ebx, 1
    jne .sort_active

    ; Single active symbol => length 1
    movzx eax, word [rbp + 0]
    mov byte [r13 + rax], 1
    jmp .done

.sort_active:
    ; Insertion sort active items by (freq asc, sym asc)
    mov ecx, 1
.isort_outer:
    cmp ecx, ebx
    jae .isort_done
    mov eax, [rbp + 576 + rcx * 4]  ; key_freq
    movzx edx, word [rbp + rcx * 2] ; key_sym
    mov r8d, ecx
    dec r8d
.isort_inner:
    cmp r8d, 0
    jl .isort_place
    mov r9d, [rbp + 576 + r8 * 4]
    cmp r9d, eax
    jb .isort_place
    ja .isort_shift
    movzx r10d, word [rbp + r8 * 2]
    cmp r10d, edx
    jbe .isort_place
.isort_shift:
    mov [rbp + 576 + r8 * 4 + 4], r9d
    movzx r10d, word [rbp + r8 * 2]
    mov [rbp + r8 * 2 + 2], r10w
    dec r8d
    jmp .isort_inner
.isort_place:
    movsxd r8, r8d              ; r8d may be -1: sign-extend before indexing
    mov [rbp + 576 + r8 * 4 + 4], eax
    mov [rbp + r8 * 2 + 2], dx
    inc ecx
    jmp .isort_outer

.isort_done:
    ; Build Huffman tree using 2-queue algorithm:
    ; Leaves at indices 0 .. ebx-1, internal nodes at ebx .. 2*ebx-2
    xor ecx, ecx
.init_leaves:
    cmp ecx, ebx
    jae .init_leaves_done
    mov eax, [rbp + 576 + rcx * 4]
    mov [rbp + 4032 + rcx * 8], rax
    mov word [rbp + 1728 + rcx * 2], -1
    inc ecx
    jmp .init_leaves
.init_leaves_done:

    xor r8d, r8d                ; leaf_idx = 0
    mov r9d, ebx                ; node_head = ebx
    mov r10d, ebx               ; next_node = ebx
    lea r11d, [ebx * 2 - 1]     ; total_nodes = 2*n - 1

.merge_loop:
    cmp r10d, r11d
    jae .merge_done

    ; Pick first minimum (leaf_idx vs node_head) -> rcx
    cmp r8d, ebx
    jae .p1_node
    cmp r9d, r10d
    jae .p1_leaf
    mov rax, [rbp + 4032 + r8 * 8]
    cmp rax, [rbp + 4032 + r9 * 8]
    jbe .p1_leaf
.p1_node:
    mov ecx, r9d
    inc r9d
    jmp .pick2
.p1_leaf:
    mov ecx, r8d
    inc r8d

.pick2:
    ; Pick second minimum -> rdx
    cmp r8d, ebx
    jae .p2_node
    cmp r9d, r10d
    jae .p2_leaf
    mov rax, [rbp + 4032 + r8 * 8]
    cmp rax, [rbp + 4032 + r9 * 8]
    jbe .p2_leaf
.p2_node:
    mov edx, r9d
    inc r9d
    jmp .do_merge
.p2_leaf:
    mov edx, r8d
    inc r8d

.do_merge:
    mov rax, [rbp + 4032 + rcx * 8]
    add rax, [rbp + 4032 + rdx * 8]
    mov [rbp + 4032 + r10 * 8], rax
    mov word [rbp + 1728 + r10 * 2], -1
    mov [rbp + 1728 + rcx * 2], r10w
    mov [rbp + 1728 + rdx * 2], r10w
    inc r10d
    jmp .merge_loop

.merge_done:
    ; Compute depths from root (r11d - 1) down to 0
    mov ecx, r11d
    dec ecx
    mov word [rbp + 2880 + rcx * 2], 0
    dec ecx
.depth_loop:
    cmp ecx, 0
    jl .depth_done
    movsx eax, word [rbp + 1728 + rcx * 2]
    movzx edx, word [rbp + 2880 + rax * 2]
    inc edx
    mov [rbp + 2880 + rcx * 2], dx
    dec ecx
    jmp .depth_loop
.depth_done:

    ; Check if any leaf depth > max_bits (r15d), clamp & balance Kraft sum
    xor r8d, r8d                ; overflow_flag = 0
    xor ecx, ecx
.clamp_loop:
    cmp ecx, ebx
    jae .clamp_done
    movzx eax, word [rbp + 2880 + rcx * 2]
    cmp eax, r15d
    jbe .clamp_ok
    mov [rbp + 2880 + rcx * 2], r15w
    mov r8d, 1
.clamp_ok:
    inc ecx
    jmp .clamp_loop

.clamp_done:
    test r8d, r8d
    jz .write_lens

    ; Kraft sum balancing: target = (1 << max_bits)
    ; Compute current Kraft sum = sum(1 << (max_bits - depth[i])) for i=0..ebx-1
.kraft_balance:
    mov r9d, 1
    mov ecx, r15d
    shl r9d, cl                 ; target = 1 << max_bits
    xor r10d, r10d              ; ksum = 0
    xor ecx, ecx
.ksum_loop:
    cmp ecx, ebx
    jae .ksum_done
    movzx eax, word [rbp + 2880 + rcx * 2]
    mov edx, r15d
    sub edx, eax
    mov eax, 1
    push rcx
    mov ecx, edx
    shl eax, cl
    pop rcx
    add r10d, eax
    inc ecx
    jmp .ksum_loop
.ksum_done:
    cmp r10d, r9d
    jbe .write_lens

    ; Excess > 0: find a leaf with depth < max_bits (preferring largest depth < max_bits)
    ; and increment its depth (halving its Kraft weight until ksum <= target)
    ; Since leaves are sorted by freq asc, higher index = higher freq, lower index = lower freq.
    ; Demoting a higher-index (or shortest-depth) leaf reduces ksum.
    mov edx, r15d
    dec edx                     ; try depth = max_bits - 1 down to 1
.find_demote_len:
    cmp edx, 1
    jl .write_lens
    xor ecx, ecx                ; scan from lowest-freq leaf up
.find_demote_leaf:
    cmp ecx, ebx
    jae .next_demote_len
    movzx eax, word [rbp + 2880 + rcx * 2]
    cmp eax, edx
    jne .next_demote_leaf
    inc word [rbp + 2880 + rcx * 2]
    jmp .kraft_balance
.next_demote_leaf:
    inc ecx
    jmp .find_demote_leaf
.next_demote_len:
    dec edx
    jmp .find_demote_len

.write_lens:
    xor ecx, ecx
.wl_loop:
    cmp ecx, ebx
    jae .done
    movzx eax, word [rbp + rcx * 2]      ; sym
    movzx edx, word [rbp + 2880 + rcx * 2] ; len
    mov [r13 + rax], dl
    inc ecx
    jmp .wl_loop

.done:
    FN_EPILOGUE 8640

; ----------------------------------------------------------------------------
; _def_encode_sym(rdi=ctx*, esi=sym, rdx=is_dist) -> rax = status
; Internal: Write a literal/length or distance symbol using fixed Huffman
;           or dynamic tables. Here used for fixed Huffman emission.
; ----------------------------------------------------------------------------
_def_fixed_write_lit:
    FN_PROLOGUE 0
    mov r12, rdi                ; ctx*
    ; RFC 1951 Section 3.2.6 fixed codes (MSB-first reversed to LSB-first)
    cmp esi, 144
    jb .r0
    cmp esi, 256
    jb .r1
    cmp esi, 280
    jb .r2
    ; 280..287: 8 bits, code = 0xC0 + (sym - 280)
    sub esi, 280
    add esi, 0xC0
    mov edi, esi
    mov esi, 8
    jmp .emit
.r0:
    ; 0..143: 8 bits, code = 0x30 + sym
    add esi, 0x30
    mov edi, esi
    mov esi, 8
    jmp .emit
.r1:
    ; 144..255: 9 bits, code = 0x190 + (sym - 144)
    sub esi, 144
    add esi, 0x190
    mov edi, esi
    mov esi, 9
    jmp .emit
.r2:
    ; 256..279: 7 bits, code = 0x00 + (sym - 256)
    sub esi, 256
    mov edi, esi
    mov esi, 7
.emit:
    mov r13d, esi               ; n_bits
    call _def_reverse_bits
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, eax
    mov edx, r13d
    call ws_bw_write_bits
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _def_len_to_sym(edi=match_len) -> eax = sym [257..285], edx = extra_val,
;                                    ecx = extra_bits
; ----------------------------------------------------------------------------
_def_len_to_sym:
    cmp edi, 258
    je .len_258
    xor r8d, r8d
    lea r9, [rel ws_def_len_base]
    lea r10, [rel ws_def_len_extra]
.loop:
    cmp r8d, 28
    jae .len_258
    movzx eax, word [r9 + r8 * 2]
    movzx ecx, byte [r10 + r8]
    mov edx, 1
    shl edx, cl
    add edx, eax                ; next base
    cmp edi, edx
    jb .found
    inc r8d
    jmp .loop
.found:
    mov edx, edi
    sub edx, eax
    lea eax, [r8d + 257]
    ret
.len_258:
    mov eax, 285
    xor edx, edx
    xor ecx, ecx
    ret

; ----------------------------------------------------------------------------
; _def_dist_to_sym(edi=match_dist) -> eax = sym [0..29], edx = extra_val,
;                                     ecx = extra_bits
; ----------------------------------------------------------------------------
_def_dist_to_sym:
    xor r8d, r8d
    lea r9, [rel ws_def_dist_base]
    lea r10, [rel ws_def_dist_extra]
.loop:
    cmp r8d, 29
    jae .last
    movzx eax, word [r9 + r8 * 2]
    movzx ecx, byte [r10 + r8]
    mov edx, 1
    shl edx, cl
    add edx, eax
    cmp edi, edx
    jb .found
    inc r8d
    jmp .loop
.last:
    movzx eax, word [r9 + 29 * 2]
    movzx ecx, byte [r10 + 29]
.found:
    mov edx, edi
    sub edx, eax
    mov eax, r8d
    ret

; ----------------------------------------------------------------------------
; _def_emit_lz_token(rdi=ctx*, esi=lit_or_len, edx=dist)
; Internal: Record a literal (dist=0) or match (dist>0, len>=3) in lz_lits/dists
;           and update lit_freqs / dist_freqs.
; ----------------------------------------------------------------------------
_def_emit_lz_token:
    mov r8d, [rdi + ws_deflate_ctx.lz_count]
    mov [rdi + ws_deflate_ctx.lz_lits + r8 * 2], si
    mov [rdi + ws_deflate_ctx.lz_dists + r8 * 2], dx
    inc r8d
    mov [rdi + ws_deflate_ctx.lz_count], r8d

    test edx, edx
    jnz .is_match
    ; Literal
    movzx eax, sil
    inc dword [rdi + ws_deflate_ctx.lit_freqs + rax * 4]
    ret

.is_match:
    push rdi
    push rdx
    mov edi, esi
    call _def_len_to_sym        ; eax = len_sym
    pop rdx
    pop rdi
    inc dword [rdi + ws_deflate_ctx.lit_freqs + rax * 4]

    push rdi
    mov edi, edx
    call _def_dist_to_sym       ; eax = dist_sym
    pop rdi
    inc dword [rdi + ws_deflate_ctx.dist_freqs + rax * 4]
    ret

; ----------------------------------------------------------------------------
; _def_flush_block(rdi=ctx*, esi=bfinal) -> rax = AEGIS_OK or err
; Internal: Emit buffered LZ77 tokens as Fixed or Dynamic Huffman block,
;           choosing Dynamic when lz_count >= 48 and Dynamic saves bits,
;           otherwise Fixed Huffman. Resets lz_count and freqs.
; ----------------------------------------------------------------------------
_def_flush_block:
    FN_PROLOGUE 384             ; [rbp+0..351]: rle_syms[320], [rbp+352]: extra
    mov r12, rdi                ; ctx*
    mov r13d, esi               ; bfinal (0 or 1)

    ; Add EOB symbol 256 to lit_freqs
    inc dword [r12 + ws_deflate_ctx.lit_freqs + 256 * 4]

    ; Decide Fixed vs Dynamic: if lz_count < 32, use Fixed (less header overhead)
    mov eax, [r12 + ws_deflate_ctx.lz_count]
    cmp eax, 32
    jb .use_fixed

    ; Build Dynamic Huffman trees
    lea rdi, [r12 + ws_deflate_ctx.lit_freqs]
    lea rsi, [r12 + ws_deflate_ctx.lit_lens]
    mov edx, 286
    mov ecx, 15
    call _def_build_tree

    lea rdi, [r12 + ws_deflate_ctx.dist_freqs]
    lea rsi, [r12 + ws_deflate_ctx.dist_lens]
    mov edx, 30
    mov ecx, 15
    call _def_build_tree

    lea rdi, [r12 + ws_deflate_ctx.lit_codes]
    lea rsi, [r12 + ws_deflate_ctx.lit_lens]
    mov edx, 286
    call _def_gen_codes

    lea rdi, [r12 + ws_deflate_ctx.dist_codes]
    lea rsi, [r12 + ws_deflate_ctx.dist_lens]
    mov edx, 30
    call _def_gen_codes

    ; Compute hlit (257..286) and hdist (1..30)
    mov ecx, 286
.hlit_trim:
    cmp ecx, 257
    jbe .hlit_ok
    cmp byte [r12 + ws_deflate_ctx.lit_lens + rcx - 1], 0
    jne .hlit_ok
    dec ecx
    jmp .hlit_trim
.hlit_ok:
    mov r14d, ecx               ; hlit

    mov ecx, 30
.hdist_trim:
    cmp ecx, 1
    jbe .hdist_ok
    cmp byte [r12 + ws_deflate_ctx.dist_lens + rcx - 1], 0
    jne .hdist_ok
    dec ecx
    jmp .hdist_trim
.hdist_ok:
    mov r15d, ecx               ; hdist

    ; Copy lit_lens[0..hlit-1] + dist_lens[0..hdist-1] into [rbp+0..]
    xor ecx, ecx
.cp_lit:
    cmp ecx, r14d
    jae .cp_dist_init
    mov al, [r12 + ws_deflate_ctx.lit_lens + rcx]
    mov [rbp + rcx], al
    inc ecx
    jmp .cp_lit
.cp_dist_init:
    xor edx, edx
.cp_dist:
    cmp edx, r15d
    jae .cp_done
    mov al, [r12 + ws_deflate_ctx.dist_lens + rdx]
    mov [rbp + rcx], al
    inc ecx
    inc edx
    jmp .cp_dist
.cp_done:
    mov ebx, ecx                ; total_lens = hlit + hdist

    ; Zero clen_freqs (20 * 4 = 80B)
    lea rdi, [r12 + ws_deflate_ctx.clen_freqs]
    xor esi, esi
    mov edx, 80
    call aegis_memset

    ; Count clen_freqs by simulating RLE pass over [rbp+0..ebx-1]
    xor ecx, ecx
.rle_cnt_loop:
    cmp ecx, ebx
    jae .rle_cnt_done
    movzx eax, byte [rbp + rcx]
    ; Count run length
    mov r8d, 1
.rle_run:
    lea r9d, [ecx + r8d]
    cmp r9d, ebx
    jae .rle_run_end
    cmp [rbp + r9], al
    jne .rle_run_end
    inc r8d
    jmp .rle_run
.rle_run_end:
    test eax, eax
    jnz .rle_nz_cnt
    ; Zero run of r8d
    cmp r8d, 11
    jae .rle_cnt_18
    cmp r8d, 3
    jae .rle_cnt_17
    add [r12 + ws_deflate_ctx.clen_freqs + 0], r8d
    add ecx, r8d
    jmp .rle_cnt_loop
.rle_cnt_17:
    cmp r8d, 10
    jbe .rle_17_ok
    mov r8d, 10
.rle_17_ok:
    inc dword [r12 + ws_deflate_ctx.clen_freqs + 17 * 4]
    add ecx, r8d
    jmp .rle_cnt_loop
.rle_cnt_18:
    cmp r8d, 138
    jbe .rle_18_ok
    mov r8d, 138
.rle_18_ok:
    inc dword [r12 + ws_deflate_ctx.clen_freqs + 18 * 4]
    add ecx, r8d
    jmp .rle_cnt_loop

.rle_nz_cnt:
    inc dword [r12 + ws_deflate_ctx.clen_freqs + rax * 4]
    inc ecx
    dec r8d
.rle_16_loop:
    cmp r8d, 3
    jb .rle_nz_tail
    mov r9d, r8d
    cmp r9d, 6
    jbe .rle_16_ok
    mov r9d, 6
.rle_16_ok:
    inc dword [r12 + ws_deflate_ctx.clen_freqs + 16 * 4]
    add ecx, r9d
    sub r8d, r9d
    jmp .rle_16_loop
.rle_nz_tail:
    add [r12 + ws_deflate_ctx.clen_freqs + rax * 4], r8d
    add ecx, r8d
    jmp .rle_cnt_loop

.rle_cnt_done:
    ; Build clen tree (max 7 bits)
    lea rdi, [r12 + ws_deflate_ctx.clen_freqs]
    lea rsi, [r12 + ws_deflate_ctx.clen_lens]
    mov edx, 19
    mov ecx, 7
    call _def_build_tree

    lea rdi, [r12 + ws_deflate_ctx.clen_codes]
    lea rsi, [r12 + ws_deflate_ctx.clen_lens]
    mov edx, 19
    call _def_gen_codes

    ; Compute hclen (4..19)
    mov ecx, 19
    lea r8, [rel ws_def_clen_order]
.hclen_trim:
    cmp ecx, 4
    jbe .hclen_ok
    movzx eax, byte [r8 + rcx - 1]
    cmp byte [r12 + ws_deflate_ctx.clen_lens + rax], 0
    jne .hclen_ok
    dec ecx
    jmp .hclen_trim
.hclen_ok:
    mov [rbp + 352], ecx        ; hclen
    mov [rbp + 356], ebx        ; total_lens

    ; Write Dynamic block header: BFINAL (1 bit) + BTYPE=2 (2 bits)
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, r13d
    or esi, (WS_DEFLATE_BTYPE_DYNAMIC << 1)
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail

    ; Write HLIT-257 (5b), HDIST-1 (5b), HCLEN-4 (4b)
    mov esi, r14d
    sub esi, 257
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 5
    call ws_bw_write_bits
    test rax, rax
    jnz .fail

    mov esi, r15d
    sub esi, 1
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 5
    call ws_bw_write_bits
    test rax, rax
    jnz .fail

    mov esi, [rbp + 352]
    sub esi, 4
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 4
    call ws_bw_write_bits
    test rax, rax
    jnz .fail

    ; Write HCLEN * 3 bits of clen_lens
    xor ebx, ebx
.emit_clen:
    cmp ebx, [rbp + 352]
    jae .emit_clen_done
    lea r8, [rel ws_def_clen_order]
    movzx eax, byte [r8 + rbx]
    movzx esi, byte [r12 + ws_deflate_ctx.clen_lens + rax]
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    inc ebx
    jmp .emit_clen

.emit_clen_done:
    ; Emit RLE-encoded code lengths using clen_codes
    xor ebx, ebx
    mov r14d, [rbp + 356]       ; total_lens
.emit_rle_loop:
    cmp ebx, r14d
    jae .emit_dyn_tokens
    movzx r15d, byte [rbp + rbx]
    mov r8d, 1
.erle_run:
    lea r9d, [ebx + r8d]
    cmp r9d, r14d
    jae .erle_run_end
    cmp [rbp + r9], r15b
    jne .erle_run_end
    inc r8d
    jmp .erle_run
.erle_run_end:
    test r15d, r15d
    jnz .erle_nz
    cmp r8d, 11
    jae .erle_18
    cmp r8d, 3
    jae .erle_17
    ; emit r8d literal zeros
    mov r13d, r8d
.erle_z_lit:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + 0]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + 0]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    inc ebx
    dec r13d
    jnz .erle_z_lit
    jmp .emit_rle_loop

.erle_17:
    cmp r8d, 10
    jbe .erle_17_len
    mov r8d, 10
.erle_17_len:
    mov r13d, r8d
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + 17 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + 17]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, r13d
    sub esi, 3
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    add ebx, r13d
    jmp .emit_rle_loop

.erle_18:
    cmp r8d, 138
    jbe .erle_18_len
    mov r8d, 138
.erle_18_len:
    mov r13d, r8d
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + 18 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + 18]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, r13d
    sub esi, 11
    mov edx, 7
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    add ebx, r13d
    jmp .emit_rle_loop

.erle_nz:
    mov [rbp + 360], r8d        ; save run len
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + r15 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + r15]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    inc ebx
    mov r13d, [rbp + 360]
    dec r13d
.erle_16_loop:
    cmp r13d, 3
    jb .erle_nz_tail
    mov r8d, r13d
    cmp r8d, 6
    jbe .erle_16_len
    mov r8d, 6
.erle_16_len:
    mov [rbp + 360], r8d
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + 16 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + 16]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, [rbp + 360]
    sub esi, 3
    mov edx, 2
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    mov r8d, [rbp + 360]
    add ebx, r8d
    sub r13d, r8d
    jmp .erle_16_loop
.erle_nz_tail:
    test r13d, r13d
    jz .emit_rle_loop
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.clen_codes + r15 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.clen_lens + r15]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    inc ebx
    dec r13d
    jmp .erle_nz_tail

.emit_dyn_tokens:
    xor ebx, ebx
    mov r14d, [r12 + ws_deflate_ctx.lz_count]
.dyn_tok_loop:
    cmp ebx, r14d
    jae .dyn_eob
    movzx esi, word [r12 + ws_deflate_ctx.lz_lits + rbx * 2]
    movzx r15d, word [r12 + ws_deflate_ctx.lz_dists + rbx * 2]
    test r15d, r15d
    jnz .dyn_match
    ; Dynamic literal
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx edx, byte [r12 + ws_deflate_ctx.lit_lens + rsi]
    movzx esi, word [r12 + ws_deflate_ctx.lit_codes + rsi * 2]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    inc ebx
    jmp .dyn_tok_loop

.dyn_match:
    mov edi, esi
    call _def_len_to_sym        ; eax=sym, edx=extra_val, ecx=extra_bits
    mov [rbp + 352], edx
    mov [rbp + 356], ecx
    mov r13d, eax
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.lit_codes + r13 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.lit_lens + r13]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    mov edx, [rbp + 356]
    test edx, edx
    jz .dyn_dist
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, [rbp + 352]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
.dyn_dist:
    mov edi, r15d
    call _def_dist_to_sym
    mov [rbp + 352], edx
    mov [rbp + 356], ecx
    mov r13d, eax
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.dist_codes + r13 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.dist_lens + r13]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    mov edx, [rbp + 356]
    test edx, edx
    jz .dyn_next
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, [rbp + 352]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
.dyn_next:
    inc ebx
    jmp .dyn_tok_loop

.dyn_eob:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    movzx esi, word [r12 + ws_deflate_ctx.lit_codes + 256 * 2]
    movzx edx, byte [r12 + ws_deflate_ctx.lit_lens + 256]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    jmp .reset_lz

; --- Fixed Huffman block ---
.use_fixed:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, r13d
    or esi, (WS_DEFLATE_BTYPE_FIXED << 1)
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail

    xor ebx, ebx
    mov r14d, [r12 + ws_deflate_ctx.lz_count]
.fix_loop:
    cmp ebx, r14d
    jae .fix_eob
    movzx esi, word [r12 + ws_deflate_ctx.lz_lits + rbx * 2]
    movzx r15d, word [r12 + ws_deflate_ctx.lz_dists + rbx * 2]
    test r15d, r15d
    jnz .fix_match
    mov rdi, r12
    call _def_fixed_write_lit
    test rax, rax
    jnz .fail
    inc ebx
    jmp .fix_loop

.fix_match:
    mov edi, esi
    call _def_len_to_sym
    mov [rbp + 352], edx
    mov [rbp + 356], ecx
    mov rdi, r12
    mov esi, eax
    call _def_fixed_write_lit
    test rax, rax
    jnz .fail
    mov edx, [rbp + 356]
    test edx, edx
    jz .fix_dist
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, [rbp + 352]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
.fix_dist:
    mov edi, r15d
    call _def_dist_to_sym
    mov [rbp + 352], edx
    mov [rbp + 356], ecx
    mov edi, eax
    mov esi, 5
    call _def_reverse_bits
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, eax
    mov edx, 5
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    mov edx, [rbp + 356]
    test edx, edx
    jz .fix_next
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, [rbp + 352]
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
.fix_next:
    inc ebx
    jmp .fix_loop

.fix_eob:
    mov rdi, r12
    mov esi, WS_DEFLATE_EOB_SYM
    call _def_fixed_write_lit
    test rax, rax
    jnz .fail

.reset_lz:
    mov dword [r12 + ws_deflate_ctx.lz_count], 0
    lea rdi, [r12 + ws_deflate_ctx.lit_freqs]
    xor esi, esi
    mov edx, 288 * 4
    call aegis_memset
    lea rdi, [r12 + ws_deflate_ctx.dist_freqs]
    xor esi, esi
    mov edx, 32 * 4
    call aegis_memset
    xor eax, eax
.fail:
    FN_EPILOGUE 384

; ----------------------------------------------------------------------------
; _def_longest_match(rdi=ctx*, esi=cur_match, edx=best_len_in)
; Internal: Walk hash chain from cur_match, returning best_len in eax and
;           best_dist in edx.
; ----------------------------------------------------------------------------
_def_longest_match:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r8d, esi                ; cur_match
    mov r9d, edx                ; best_len
    xor r10d, r10d              ; best_dist = 0

    mov r11d, [r12 + ws_deflate_ctx.str_start]
    mov eax, [r12 + ws_deflate_ctx.lookahead]
    cmp eax, WS_DEFLATE_MAX_MATCH
    jbe .max_ok
    mov eax, WS_DEFLATE_MAX_MATCH
.max_ok:
    mov r13d, eax               ; max_len = min(lookahead, 258)
    cmp r13d, WS_DEFLATE_MIN_MATCH
    jb .done

    mov r14d, [r12 + ws_deflate_ctx.max_chain]
    cmp r9d, [r12 + ws_deflate_ctx.good_match]
    jb .chain_ok
    shr r14d, 2
    test r14d, r14d
    jnz .chain_ok
    mov r14d, 1
.chain_ok:
    mov r15d, [r12 + ws_deflate_ctx.win_size]
    lea rbx, [r12 + ws_deflate_ctx.window]
    lea rsi, [rbx + r11]

.loop:
    cmp r8d, WS_DEFLATE_NIL_POS
    je .done
    test r14d, r14d
    jz .done
    mov ecx, r11d
    sub ecx, r8d                ; dist = str_start - cur_match
    jbe .done
    cmp ecx, r15d
    ja .done

    ; Quick check at best_len and 0
    mov edx, r9d
    cmp edx, r13d
    jae .done
    lea rdi, [rbx + r8]
    mov al, [rsi + rdx]
    cmp al, [rdi + rdx]
    jne .next_chain

    ; Compare from 0 up to r13d
    xor edx, edx
.cmp_loop:
    cmp edx, r13d
    jae .cmp_end
    mov al, [rsi + rdx]
    cmp al, [rdi + rdx]
    jne .cmp_end
    inc edx
    jmp .cmp_loop
.cmp_end:
    cmp edx, r9d
    jbe .next_chain
    mov r9d, edx
    mov r10d, ecx
    cmp r9d, [r12 + ws_deflate_ctx.nice_match]
    jae .done
    cmp r9d, r13d
    jae .done

.next_chain:
    mov eax, [r12 + ws_deflate_ctx.window_mask]
    and eax, r8d
    mov r8d, [r12 + ws_deflate_ctx.prev + rax * 4]
    dec r14d
    jmp .loop

.done:
    mov eax, r9d
    mov edx, r10d
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _def_insert_hash(rdi=ctx*, esi=pos) -> eax = previous head
; Internal: Insert 3-byte hash at window[pos..pos+2] into hash chain.
; ----------------------------------------------------------------------------
_def_insert_hash:
    movzx eax, byte [rdi + ws_deflate_ctx.window + rsi]
    shl eax, 10
    movzx ecx, byte [rdi + ws_deflate_ctx.window + rsi + 1]
    shl ecx, 5
    xor eax, ecx
    movzx ecx, byte [rdi + ws_deflate_ctx.window + rsi + 2]
    xor eax, ecx
    and eax, WS_DEFLATE_HASH_MASK

    mov edx, [rdi + ws_deflate_ctx.head + rax * 4]
    mov ecx, [rdi + ws_deflate_ctx.window_mask]
    and ecx, esi
    mov [rdi + ws_deflate_ctx.prev + rcx * 4], edx
    mov [rdi + ws_deflate_ctx.head + rax * 4], esi
    mov eax, edx
    ret

; ----------------------------------------------------------------------------
; _def_slide_window(rdi=ctx*)
; Internal: Slide window left by win_size when str_start >= 2*win_size - 258.
; ----------------------------------------------------------------------------
_def_slide_window:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, [r12 + ws_deflate_ctx.win_size]

    lea rdi, [r12 + ws_deflate_ctx.window]
    lea rsi, [r12 + ws_deflate_ctx.window + r13]
    mov edx, r13d
    call aegis_memcpy

    sub [r12 + ws_deflate_ctx.str_start], r13d
    sub [r12 + ws_deflate_ctx.block_start], r13d

    ; Adjust head[]
    xor ecx, ecx
.h_loop:
    cmp ecx, WS_DEFLATE_HASH_SIZE
    jae .h_done
    mov eax, [r12 + ws_deflate_ctx.head + rcx * 4]
    cmp eax, WS_DEFLATE_NIL_POS
    je .h_next
    cmp eax, r13d
    jae .h_sub
    mov dword [r12 + ws_deflate_ctx.head + rcx * 4], WS_DEFLATE_NIL_POS
    jmp .h_next
.h_sub:
    sub eax, r13d
    mov [r12 + ws_deflate_ctx.head + rcx * 4], eax
.h_next:
    inc ecx
    jmp .h_loop
.h_done:

    ; Adjust prev[]
    xor ecx, ecx
.p_loop:
    cmp ecx, r13d
    jae .p_done
    mov eax, [r12 + ws_deflate_ctx.prev + rcx * 4]
    cmp eax, WS_DEFLATE_NIL_POS
    je .p_next
    cmp eax, r13d
    jae .p_sub
    mov dword [r12 + ws_deflate_ctx.prev + rcx * 4], WS_DEFLATE_NIL_POS
    jmp .p_next
.p_sub:
    sub eax, r13d
    mov [r12 + ws_deflate_ctx.prev + rcx * 4], eax
.p_next:
    inc ecx
    jmp .p_loop
.p_done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_deflate_compress(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                     r8=out_cap, r9=flush) -> rax = bytes_written (>=0) or err
; Purpose : Compress input bytes into RFC 1951 DEFLATE stream.
; Inputs  : rdi = ws_deflate_ctx*, rsi = in_ptr, rdx = in_len,
;           rcx = out_ptr, r8 = out_cap, r9d = flush (WS_NO_FLUSH/SYNC/FINISH)
; Return  : rax >= 0 (bytes written to out_ptr), or negative AEGIS_ERR_*
; Clobbers: r10, r11
; Stack   : 32 bytes
; ----------------------------------------------------------------------------
ws_deflate_compress:
    FN_PROLOGUE 32              ; [rbp+0]: in_ptr, [rbp+8]: in_len, [rbp+16]: in_pos, [rbp+24]: flush
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .in_ptr_ok
    test rsi, rsi
    jz .inval
.in_ptr_ok:
    test r8, r8
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; ctx*
    mov [rbp + 0], rsi          ; in_ptr
    mov [rbp + 8], rdx          ; in_len
    mov qword [rbp + 16], 0     ; in_pos
    mov [rbp + 24], r9d         ; flush

    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov rsi, rcx
    mov rdx, r8
    call ws_bw_set_output
    test rax, rax
    jnz .fail

    ; Level 0: emit stored blocks directly
    cmp dword [r12 + ws_deflate_ctx.level], 0
    je .level0_stored

    ; Main LZ77 feed + match loop
.feed_loop:
    ; Slide first when the cursor is within one max-match of the window end
    mov ecx, [r12 + ws_deflate_ctx.win_size]
    shl ecx, 1                  ; 2 * win_size
    mov edx, ecx
    sub edx, WS_DEFLATE_MAX_MATCH
    cmp [r12 + ws_deflate_ctx.str_start], edx
    jb .no_slide
    mov rdi, r12
    call _def_slide_window
    mov ecx, [r12 + ws_deflate_ctx.win_size]
    shl ecx, 1
.no_slide:
    ; Fill window up to 2*win_size - str_start - lookahead
    mov eax, [r12 + ws_deflate_ctx.str_start]
    add eax, [r12 + ws_deflate_ctx.lookahead]
    cmp eax, ecx
    jae .process_lookahead
    mov r8, [rbp + 8]
    sub r8, [rbp + 16]          ; remaining input
    jz .process_lookahead

    sub ecx, eax                ; free space in window
    cmp r8, rcx
    jbe .copy_in
    mov r8, rcx
.copy_in:
    lea rdi, [r12 + ws_deflate_ctx.window + rax]
    mov rsi, [rbp + 0]
    add rsi, [rbp + 16]
    mov rdx, r8
    push r8
    call aegis_memcpy
    pop r8
    add [rbp + 16], r8
    add [r12 + ws_deflate_ctx.lookahead], r8d
    add [r12 + ws_deflate_ctx.total_in], r8

.process_lookahead:
    mov eax, [r12 + ws_deflate_ctx.lookahead]
    cmp eax, WS_DEFLATE_MAX_MATCH
    jae .have_lookahead
    mov rcx, [rbp + 16]         ; short lookahead and input left: refill first
    cmp rcx, [rbp + 8]
    jb .feed_loop
.have_lookahead:
    test eax, eax
    jz .check_flush

    ; Need at least MIN_MATCH (3) unless flushing
    cmp eax, WS_DEFLATE_MIN_MATCH
    jae .can_match
    cmp dword [rbp + 24], WS_NO_FLUSH
    je .feed_more_or_done

    ; Flushing with < 3 bytes left: emit remaining as literals
    cmp dword [r12 + ws_deflate_ctx.prev_avail], 0
    je .emit_tail_lit
    ; Emit pending lazy match first? No, just emit prev literal if any
    mov eax, [r12 + ws_deflate_ctx.str_start]
    dec eax
    movzx esi, byte [r12 + ws_deflate_ctx.window + rax]
    mov rdi, r12
    xor edx, edx
    call _def_emit_lz_token
    mov dword [r12 + ws_deflate_ctx.prev_avail], 0
.emit_tail_lit:
    mov eax, [r12 + ws_deflate_ctx.str_start]
    movzx esi, byte [r12 + ws_deflate_ctx.window + rax]
    mov rdi, r12
    xor edx, edx
    call _def_emit_lz_token
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    jmp .check_lz_full

.feed_more_or_done:
    mov rax, [rbp + 16]
    cmp rax, [rbp + 8]
    jb .feed_loop
    jmp .check_flush

.can_match:
    mov rdi, r12
    mov esi, [r12 + ws_deflate_ctx.str_start]
    call _def_insert_hash       ; eax = prev head
    mov esi, eax
    mov rdi, r12
    mov edx, 2                  ; min match - 1
    call _def_longest_match     ; eax = match_len, edx = match_dist

    ; Lazy match check (level >= 4)
    cmp dword [r12 + ws_deflate_ctx.level], 4
    jb .greedy_mode

    cmp dword [r12 + ws_deflate_ctx.prev_avail], 0
    je .lazy_no_prev

    ; We have a pending prev match: compare new match (eax) vs prev_len
    cmp eax, [r12 + ws_deflate_ctx.prev_len]
    ja .lazy_use_new

    ; Emit prev match!
    mov rdi, r12
    mov esi, [r12 + ws_deflate_ctx.prev_len]
    mov edx, [r12 + ws_deflate_ctx.prev_dist]
    call _def_emit_lz_token

    ; Advance str_start by prev_len - 1 (1 already advanced)
    mov ebx, [r12 + ws_deflate_ctx.prev_len]
    dec ebx
    mov dword [r12 + ws_deflate_ctx.prev_avail], 0
.adv_lazy:
    dec ebx
    jz .adv_lazy_done
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    cmp dword [r12 + ws_deflate_ctx.lookahead], WS_DEFLATE_MIN_MATCH
    jb .adv_lazy
    mov rdi, r12
    mov esi, [r12 + ws_deflate_ctx.str_start]
    call _def_insert_hash
    jmp .adv_lazy
.adv_lazy_done:
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    jmp .check_lz_full

.lazy_use_new:
    ; Emit literal at str_start - 1, keep new match as prev
    mov ecx, [r12 + ws_deflate_ctx.str_start]
    dec ecx
    movzx esi, byte [r12 + ws_deflate_ctx.window + rcx]
    mov rdi, r12
    mov [rbp + 28], eax         ; save new match_len? No, 28 is inside 32B frame
    push rax
    push rdx
    xor edx, edx
    call _def_emit_lz_token
    pop rdx
    pop rax
    mov [r12 + ws_deflate_ctx.prev_len], eax
    mov [r12 + ws_deflate_ctx.prev_dist], edx
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    jmp .check_lz_full

.lazy_no_prev:
    cmp eax, WS_DEFLATE_MIN_MATCH
    jb .emit_single_lit
    mov [r12 + ws_deflate_ctx.prev_len], eax
    mov [r12 + ws_deflate_ctx.prev_dist], edx
    mov dword [r12 + ws_deflate_ctx.prev_avail], 1
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    jmp .check_lz_full

.greedy_mode:
    cmp eax, WS_DEFLATE_MIN_MATCH
    jb .emit_single_lit
    mov ebx, eax
    mov rdi, r12
    mov esi, eax
    call _def_emit_lz_token
.adv_greedy:
    dec ebx
    jz .adv_greedy_done
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    cmp dword [r12 + ws_deflate_ctx.lookahead], WS_DEFLATE_MIN_MATCH
    jb .adv_greedy
    mov rdi, r12
    mov esi, [r12 + ws_deflate_ctx.str_start]
    call _def_insert_hash
    jmp .adv_greedy
.adv_greedy_done:
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]
    jmp .check_lz_full

.emit_single_lit:
    mov eax, [r12 + ws_deflate_ctx.str_start]
    movzx esi, byte [r12 + ws_deflate_ctx.window + rax]
    mov rdi, r12
    xor edx, edx
    call _def_emit_lz_token
    inc dword [r12 + ws_deflate_ctx.str_start]
    dec dword [r12 + ws_deflate_ctx.lookahead]

.check_lz_full:
    cmp dword [r12 + ws_deflate_ctx.lz_count], WS_DEFLATE_LZ_CAP
    jb .process_lookahead
    mov rdi, r12
    xor esi, esi                ; BFINAL = 0
    call _def_flush_block
    test rax, rax
    jnz .fail
    jmp .process_lookahead

.check_flush:
    mov eax, [rbp + 24]
    cmp eax, WS_NO_FLUSH
    je .done_ok

    ; If prev_avail is still set (shouldn't be if lookahead==0, but guard), flush it
    cmp dword [r12 + ws_deflate_ctx.prev_avail], 0
    je .do_flush_block
    mov rdi, r12
    mov esi, [r12 + ws_deflate_ctx.prev_len]
    mov edx, [r12 + ws_deflate_ctx.prev_dist]
    call _def_emit_lz_token
    mov dword [r12 + ws_deflate_ctx.prev_avail], 0

.do_flush_block:
    cmp dword [rbp + 24], WS_FINISH
    je .do_finish

    ; WS_SYNC_FLUSH: emit block with BFINAL=0 if lz_count > 0, then empty stored block
    cmp dword [r12 + ws_deflate_ctx.lz_count], 0
    je .sync_empty_stored
    mov rdi, r12
    xor esi, esi
    call _def_flush_block
    test rax, rax
    jnz .fail
.sync_empty_stored:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    xor esi, esi                ; BFINAL=0, BTYPE=00
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    call ws_bw_align_byte
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, 0xFFFF0000         ; LEN=0x0000, NLEN=0xFFFF
    mov edx, 32
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    jmp .done_ok

.do_finish:
    mov rdi, r12
    mov esi, 1                  ; BFINAL=1
    call _def_flush_block
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    call ws_bw_flush
    test rax, rax
    jnz .fail
    jmp .done_ok

; --- Level 0: Uncompressed stored blocks ---
.level0_stored:
    mov r13, [rbp + 8]          ; remaining in_len
    mov r14, [rbp + 0]          ; cur in_ptr
    test r13, r13
    jnz .l0_loop
    ; Empty input with flush
    cmp dword [rbp + 24], WS_NO_FLUSH
    je .done_ok
    xor esi, esi
    cmp dword [rbp + 24], WS_FINISH
    jne .l0_empty_hdr
    mov esi, 1
.l0_empty_hdr:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, 0xFFFF0000
    mov edx, 32
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    jmp .done_ok

.l0_loop:
    test r13, r13
    jz .l0_sync_check
    mov r15, r13
    cmp r15, 65535
    jbe .l0_chunk_ok
    mov r15, 65535
.l0_chunk_ok:
    xor esi, esi
    cmp r15, r13
    jne .l0_hdr
    cmp dword [rbp + 24], WS_FINISH
    jne .l0_hdr
    mov esi, 1
.l0_hdr:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov edx, 3
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    call ws_bw_align_byte
    test rax, rax
    jnz .fail
    mov eax, r15d
    mov edx, eax
    xor edx, 0xFFFF
    shl edx, 16
    or eax, edx
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov esi, eax
    mov edx, 32
    call ws_bw_write_bits
    test rax, rax
    jnz .fail
    lea rdi, [r12 + ws_deflate_ctx.bw]
    mov rsi, r14
    mov rdx, r15
    call ws_bw_write_bytes
    test rax, rax
    jnz .fail
    add r14, r15
    sub r13, r15
    add [r12 + ws_deflate_ctx.total_in], r15
    jmp .l0_loop

.l0_sync_check:
    cmp dword [rbp + 24], WS_SYNC_FLUSH
    je .sync_empty_stored

.done_ok:
    lea rdi, [r12 + ws_deflate_ctx.bw]
    call ws_bw_bytes_written
    add [r12 + ws_deflate_ctx.total_out], rax
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; ws_deflate_oneshot(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                    r8=out_cap, r9=out_written*) -> rax = AEGIS_OK or err
; Purpose : Reset ctx and compress a complete buffer with WS_FINISH.
; Inputs  : rdi = ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = size_t* out_written
; Return  : rax = AEGIS_OK or negative error code
; Clobbers: r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_deflate_oneshot:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test r9, r9
    jz .inval
    mov qword [r9], 0

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8
    push r9
    sub rsp, 8

    call ws_deflate_reset
    test rax, rax
    jnz .fail_pop

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, rbx
    mov r9d, WS_FINISH
    call ws_deflate_compress
    add rsp, 8
    pop r9
    test rax, rax
    js .fail
    mov [r9], rax
    xor eax, eax
    FN_EPILOGUE 0

.fail_pop:
    add rsp, 8
    pop r9
.fail:
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
