; ============================================================================
; src/ws_frame/ws_reasm.asm — Streaming Fragmentation & Control Dispatcher
; ============================================================================
; Implements RFC 6455 §5.4 & §5.5 streaming frame reassembly:
;   - Incremental byte-stream feeding (`ws_rx_feed`) across arbitrary splits
;   - Interleaved Control frames (Ping 0x9, Pong 0xA, Close 0x8) dispatched
;     immediately mid-fragmented-message without disturbing active data
;     buffer, fragment counters, or incremental UTF-8 DFA state
;   - Incremental UTF-8 validation on Text frames (skipped if RSV1 compressed
;     or WS_CFG_SKIP_UTF8 is set)
;   - Strict fragmentation state machine (rejects unexpected Continuation or
;     new Text/Binary while a fragmented message is active)
; ============================================================================
default rel

%include "ws_frame.inc"

extern aegis_memset
extern aegis_memcpy
extern ws_frame_default_config
extern ws_frame_status_to_close_code
extern ws_wire_peek_hdr_needed
extern ws_wire_decode_hdr
extern ws_xor_mask
extern ws_xor_mask_copy
extern ws_utf8_init
extern ws_utf8_reset
extern ws_utf8_feed
extern ws_utf8_finish
extern ws_close_validate_payload

section .text
global ws_rx_init
global ws_rx_reset
global ws_rx_set_config
global ws_rx_feed
global ws_rx_has_active_msg
global ws_rx_active_msg_len
global ws_rx_get_stats
global ws_rx_is_error
global ws_rx_get_last_error
global ws_rx_peek_cur_hdr

; ----------------------------------------------------------------------------
; ws_rx_init(rdi=ws_rx_state*, rsi=role, rdx=data_buf, rcx=data_cap) -> rax
; Purpose:   Initializes a ws_rx_state receiver with default config for role
;            and caller-supplied reassembly buffer.
; Inputs:    rdi = ws_rx_state* (400 bytes)
;            rsi = WS_ROLE_SERVER (0) or WS_ROLE_CLIENT (1)
;            rdx = data_buf_ptr (may be NULL if data_cap == 0)
;            rcx = data_buf_cap (bytes)
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_rx_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp rsi, WS_ROLE_CLIENT
    ja .inval
    test rcx, rcx
    jz .zero_ok
    test rdx, rdx
    jz .inval

.zero_ok:
    mov r12, rdi                ; rx*
    mov r13, rsi                ; role
    mov r14, rdx                ; data_buf
    mov r15, rcx                ; data_cap

    xor esi, esi
    mov rdx, WS_RX_STATE_SIZE
    call aegis_memset

    mov rdi, r12                ; &rx->cfg is at offset 0
    mov rsi, r13
    call ws_frame_default_config
    test rax, rax
    js .inval

    mov [r12 + ws_rx_state.data_buf_ptr], r14
    mov [r12 + ws_rx_state.data_buf_cap], r15

    lea rdi, [r12 + ws_rx_state.utf8]
    call ws_utf8_init

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_rx_reset(rdi=ws_rx_state*) -> rax = status
; Purpose:   Resets receiver wire, fragmentation, and UTF-8 state while
;            preserving cfg and data_buf_ptr/cap.
; Inputs:    rdi = ws_rx_state*
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_rx_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_HDR_BASE
    mov byte [r12 + ws_rx_state.hdr_have], 0
    mov byte [r12 + ws_rx_state.hdr_need], 0
    mov byte [r12 + ws_rx_state.cur_mask_phase], 0
    mov byte [r12 + ws_rx_state.msg_active], 0
    mov byte [r12 + ws_rx_state.msg_opcode], 0
    mov byte [r12 + ws_rx_state.msg_rsv1], 0
    mov byte [r12 + ws_rx_state.msg_compressed], 0
    mov byte [r12 + ws_rx_state.in_ctrl], 0
    mov dword [r12 + ws_rx_state.ctrl_len], 0
    mov qword [r12 + ws_rx_state.cur_payload_rem], 0
    mov qword [r12 + ws_rx_state.msg_frag_count], 0
    mov qword [r12 + ws_rx_state.msg_total_len], 0
    mov qword [r12 + ws_rx_state.data_buf_len], 0
    mov word [r12 + ws_rx_state.last_close_code], 0
    mov word [r12 + ws_rx_state.last_err_code], 0
    mov dword [r12 + ws_rx_state.last_status], 0

    lea rdi, [r12 + ws_rx_state.utf8]
    call ws_utf8_reset

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_rx_set_config(rdi=ws_rx_state*, rsi=const ws_rx_config*) -> rax = status
; Purpose:   Updates receiver configuration struct.
; Inputs:    rdi = ws_rx_state*, rsi = const ws_rx_config*
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_rx_set_config:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    cmp dword [rsi + ws_rx_config.role], WS_ROLE_CLIENT
    ja .inval

    ; Copy 48 bytes from rsi to rdi + ws_rx_state.cfg (offset 0)
    mov rdx, WS_RX_CONFIG_SIZE
    call aegis_memcpy
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_rx_has_active_msg(rdi=const ws_rx_state*) -> rax = 1 if active else 0
; Purpose:   Returns 1 if a fragmented data message is currently in progress.
; Inputs:    rdi = const ws_rx_state*
; Return:    rax = 1 or 0.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_rx_has_active_msg:
    xor eax, eax
    test rdi, rdi
    jz .done
    movzx eax, byte [rdi + ws_rx_state.msg_active]
.done:
    ret

; ----------------------------------------------------------------------------
; ws_rx_active_msg_len(rdi=const ws_rx_state*) -> rax = accumulated bytes
; Purpose:   Returns byte length accumulated so far for the active message.
; Inputs:    rdi = const ws_rx_state*
; Return:    rax = accumulated byte length (0 if NULL).
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_rx_active_msg_len:
    xor eax, eax
    test rdi, rdi
    jz .done
    mov rax, [rdi + ws_rx_state.msg_total_len]
.done:
    ret

; ----------------------------------------------------------------------------
; ws_rx_get_stats(rdi=const ws_rx_state*, rsi=ws_frame_stats*) -> rax = status
; Purpose:   Copies receiver counters and error/close diagnostics to out struct.
; Inputs:    rdi = const ws_rx_state*, rsi = ws_frame_stats* (64 bytes)
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_rx_get_stats:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rax, [rdi + ws_rx_state.frames_rx]
    mov [rsi + ws_frame_stats.frames_rx], rax
    mov rax, [rdi + ws_rx_state.ctrl_rx]
    mov [rsi + ws_frame_stats.ctrl_rx], rax
    mov rax, [rdi + ws_rx_state.data_bytes_rx]
    mov [rsi + ws_frame_stats.data_bytes_rx], rax
    mov rax, [rdi + ws_rx_state.total_wire_rx]
    mov [rsi + ws_frame_stats.total_wire_rx], rax
    mov rax, [rdi + ws_rx_state.msg_frag_count]
    mov [rsi + ws_frame_stats.msg_frag_count], rax
    mov rax, [rdi + ws_rx_state.msg_total_len]
    mov [rsi + ws_frame_stats.msg_total_len], rax
    mov ax, [rdi + ws_rx_state.last_close_code]
    mov [rsi + ws_frame_stats.last_close_code], ax
    mov ax, [rdi + ws_rx_state.last_err_code]
    mov [rsi + ws_frame_stats.last_err_code], ax
    mov eax, [rdi + ws_rx_state.last_status]
    mov [rsi + ws_frame_stats.last_status], eax
    mov qword [rsi + ws_frame_stats.reserved], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_rx_feed(rdi=ws_rx_state*, rsi=in_buf, rdx=in_len, rcx=ws_msg_event*) -> rax
; Purpose:   Feeds wire bytes into the streaming WebSocket receiver.
;            Stops and returns immediately whenever a complete message, an
;            interleaved control frame (Ping/Pong/Close), or a fatal error
;            is produced, or when all input bytes are consumed (NEED_MORE).
; Inputs:    rdi = ws_rx_state*
;            rsi = input wire buffer (may be NULL iff in_len == 0)
;            rdx = input byte length
;            rcx = output ws_msg_event* (64 bytes)
; Return:    rax >= 0: wire bytes consumed in this call (0..in_len)
;            rax <  0: negative aegis_status on WS_EVT_ERROR (or AEGIS_ERR_INVAL)
;            evt->wire_bytes always holds bytes consumed during this call.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 16 (local scratch for close_code / consumed).
; ----------------------------------------------------------------------------
ws_rx_feed:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    test rdx, rdx
    jz .in_ptr_ok
    test rsi, rsi
    jz .inval

.in_ptr_ok:
    mov r12, rdi                ; r12 = ws_rx_state*
    mov r13, rsi                ; r13 = current in_buf ptr
    mov r14, rdx                ; r14 = remaining in_len
    mov r15, rcx                ; r15 = ws_msg_event*
    xor rbx, rbx                ; rbx = wire bytes consumed in this call

    ; Zero-initialize output ws_msg_event (64 bytes)
    mov rdi, r15
    xor esi, esi
    mov rdx, WS_MSG_EVENT_SIZE
    call aegis_memset

    ; Check if receiver is already in sticky error state
    cmp dword [r12 + ws_rx_state.wire_stage], WS_STAGE_ERROR
    jne .feed_loop
    movsxd rax, dword [r12 + ws_rx_state.last_status]
    mov [r15 + ws_msg_event.err_status], eax
    mov ax, [r12 + ws_rx_state.last_err_code]
    mov [r15 + ws_msg_event.close_code], ax
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_ERROR
    movsxd rax, dword [r12 + ws_rx_state.last_status]
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; Main streaming state machine loop
; ----------------------------------------------------------------------------
.feed_loop:
    mov eax, [r12 + ws_rx_state.wire_stage]
    cmp eax, WS_STAGE_HDR_BASE
    je .stage_hdr_base
    cmp eax, WS_STAGE_HDR_REST
    je .stage_hdr_rest
    cmp eax, WS_STAGE_PAYLOAD
    je .stage_payload
    jmp .sticky_err

; --- Stage 0: Collect first 2 bytes of frame header ---
.stage_hdr_base:
    movzx ecx, byte [r12 + ws_rx_state.hdr_have]
    cmp ecx, 2
    jae .hdr_base_ready
    test r14, r14
    jz .ret_need_more

    mov al, [r13]
    lea r8, [r12 + ws_rx_state.hdr_buf]
    mov [r8 + rcx], al
    inc ecx
    mov [r12 + ws_rx_state.hdr_have], cl
    inc r13
    dec r14
    inc rbx
    inc qword [r12 + ws_rx_state.total_wire_rx]
    jmp .stage_hdr_base

.hdr_base_ready:
    lea rdi, [r12 + ws_rx_state.hdr_buf]
    mov rsi, 2
    call ws_wire_peek_hdr_needed
    test rax, rax
    js .latch_error
    mov [r12 + ws_rx_state.hdr_need], al
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_HDR_REST

; --- Stage 1: Collect remaining header bytes up to hdr_need ---
.stage_hdr_rest:
    movzx ecx, byte [r12 + ws_rx_state.hdr_have]
    movzx edx, byte [r12 + ws_rx_state.hdr_need]
    cmp ecx, edx
    jae .hdr_complete
    test r14, r14
    jz .ret_need_more

    ; take = min(hdr_need - hdr_have, in_rem)
    sub edx, ecx
    cmp rdx, r14
    cmova rdx, r14
    mov [rbp], rdx              ; save take

    lea rdi, [r12 + ws_rx_state.hdr_buf]
    add rdi, rcx
    mov rsi, r13
    call aegis_memcpy

    mov rdx, [rbp]
    add [r12 + ws_rx_state.hdr_have], dl
    add r13, rdx
    sub r14, rdx
    add rbx, rdx
    add [r12 + ws_rx_state.total_wire_rx], rdx

    movzx ecx, byte [r12 + ws_rx_state.hdr_have]
    movzx edx, byte [r12 + ws_rx_state.hdr_need]
    cmp ecx, edx
    jb .ret_need_more

.hdr_complete:
    lea rdi, [r12 + ws_rx_state.hdr_buf]
    movzx esi, byte [r12 + ws_rx_state.hdr_need]
    lea rdx, [r12 + ws_rx_state.cur_hdr]
    lea rcx, [r12 + ws_rx_state.cfg]
    call ws_wire_decode_hdr
    test rax, rax
    js .latch_error

    ; Initialize per-frame payload tracking
    mov byte [r12 + ws_rx_state.cur_mask_phase], 0
    mov rax, [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.payload_len]
    mov [r12 + ws_rx_state.cur_payload_rem], rax

    ; Branch on Control vs Data opcode
    movzx ecx, byte [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.opcode]
    cmp ecx, WS_OP_CLOSE
    jb .start_data_frame

    ; --- Control frame (0x8..0xA): interleaved safe! ---
    mov byte [r12 + ws_rx_state.in_ctrl], 1
    mov dword [r12 + ws_rx_state.ctrl_len], 0
    test rax, rax
    jz .complete_ctrl_frame
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_PAYLOAD
    jmp .stage_payload

.start_data_frame:
    mov byte [r12 + ws_rx_state.in_ctrl], 0
    cmp ecx, WS_OP_CONT
    jne .new_data_msg

    ; Continuation frame requires an active fragmented message
    cmp byte [r12 + ws_rx_state.msg_active], 0
    je .proto_err
    jmp .check_data_limits

.new_data_msg:
    ; New Text/Binary frame forbidden while fragmented message is active
    cmp byte [r12 + ws_rx_state.msg_active], 0
    jne .proto_err

    mov byte [r12 + ws_rx_state.msg_active], 1
    mov [r12 + ws_rx_state.msg_opcode], cl
    mov dl, [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.rsv1]
    mov [r12 + ws_rx_state.msg_rsv1], dl
    test dl, dl
    setnz al
    mov [r12 + ws_rx_state.msg_compressed], al
    mov qword [r12 + ws_rx_state.msg_frag_count], 0
    mov qword [r12 + ws_rx_state.msg_total_len], 0
    mov qword [r12 + ws_rx_state.data_buf_len], 0

    lea rdi, [r12 + ws_rx_state.utf8]
    call ws_utf8_reset

.check_data_limits:
    inc qword [r12 + ws_rx_state.msg_frag_count]
    mov rax, [r12 + ws_rx_state.cfg + ws_rx_config.max_fragments]
    test rax, rax
    jz .check_msg_len
    cmp [r12 + ws_rx_state.msg_frag_count], rax
    ja .too_large_err

.check_msg_len:
    mov r8, [r12 + ws_rx_state.cur_payload_rem]
    mov r9, [r12 + ws_rx_state.msg_total_len]
    add r9, r8
    jc .too_large_err           ; 64-bit unsigned overflow

    mov rax, [r12 + ws_rx_state.cfg + ws_rx_config.max_msg_len]
    test rax, rax
    jnz .have_max_msg
    mov rax, WS_DEFAULT_MAX_MSG_LEN
.have_max_msg:
    cmp r9, rax
    ja .too_large_err

    ; Check caller reassembly buffer capacity
    cmp r9, [r12 + ws_rx_state.data_buf_cap]
    ja .overflow_err

    test r8, r8
    jz .complete_data_frame
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_PAYLOAD

; --- Stage 2: Stream payload bytes ---
.stage_payload:
    mov r8, [r12 + ws_rx_state.cur_payload_rem]
    test r8, r8
    jz .frame_payload_done
    test r14, r14
    jz .ret_need_more

    ; take = min(in_rem, cur_payload_rem)
    mov r9, r14
    cmp r9, r8
    cmova r9, r8
    mov [rbp], r9               ; [rbp] = take

    cmp byte [r12 + ws_rx_state.in_ctrl], 0
    jne .payload_ctrl

    ; --- Data payload chunk: copy/unmask directly into data_buf_ptr + data_buf_len ---
    mov rdi, [r12 + ws_rx_state.data_buf_ptr]
    add rdi, [r12 + ws_rx_state.data_buf_len]
    mov rsi, r13
    mov rdx, r9
    cmp byte [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.masked], 0
    je .data_unmasked_copy

    mov ecx, [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.mask_key]
    movzx r8d, byte [r12 + ws_rx_state.cur_mask_phase]
    call ws_xor_mask_copy
    test rax, rax
    js .latch_error
    mov [r12 + ws_rx_state.cur_mask_phase], al
    jmp .data_utf8_check

.data_unmasked_copy:
    call aegis_memcpy

.data_utf8_check:
    ; Validate UTF-8 incrementally for uncompressed Text messages
    cmp byte [r12 + ws_rx_state.msg_opcode], WS_OP_TEXT
    jne .data_advance
    cmp byte [r12 + ws_rx_state.msg_compressed], 0
    jne .data_advance
    test dword [r12 + ws_rx_state.cfg + ws_rx_config.flags], WS_CFG_SKIP_UTF8
    jnz .data_advance

    lea rdi, [r12 + ws_rx_state.utf8]
    mov rsi, [r12 + ws_rx_state.data_buf_ptr]
    add rsi, [r12 + ws_rx_state.data_buf_len]
    mov rdx, [rbp]
    call ws_utf8_feed
    test rax, rax
    js .latch_error

.data_advance:
    mov r9, [rbp]
    add [r12 + ws_rx_state.data_buf_len], r9
    add [r12 + ws_rx_state.msg_total_len], r9
    add [r12 + ws_rx_state.data_bytes_rx], r9
    jmp .payload_advance_wire

.payload_ctrl:
    ; --- Control payload chunk: copy/unmask into ctrl_buf + ctrl_len ---
    mov eax, [r12 + ws_rx_state.ctrl_len]
    lea rdi, [r12 + ws_rx_state.ctrl_buf]
    add rdi, rax
    mov rsi, r13
    mov rdx, r9
    cmp byte [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.masked], 0
    je .ctrl_unmasked_copy

    mov ecx, [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.mask_key]
    movzx r8d, byte [r12 + ws_rx_state.cur_mask_phase]
    call ws_xor_mask_copy
    test rax, rax
    js .latch_error
    mov [r12 + ws_rx_state.cur_mask_phase], al
    jmp .ctrl_advance

.ctrl_unmasked_copy:
    call aegis_memcpy

.ctrl_advance:
    mov r9, [rbp]
    add [r12 + ws_rx_state.ctrl_len], r9d

.payload_advance_wire:
    mov r9, [rbp]
    add r13, r9
    sub r14, r9
    add rbx, r9
    add [r12 + ws_rx_state.total_wire_rx], r9
    sub [r12 + ws_rx_state.cur_payload_rem], r9
    jnz .ret_need_more

.frame_payload_done:
    cmp byte [r12 + ws_rx_state.in_ctrl], 0
    jne .complete_ctrl_frame

; --- Complete Data Frame ---
.complete_data_frame:
    inc qword [r12 + ws_rx_state.frames_rx]
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_HDR_BASE
    mov byte [r12 + ws_rx_state.hdr_have], 0
    mov byte [r12 + ws_rx_state.hdr_need], 0

    ; If FIN == 0, stay in msg_active and continue reading next fragment
    cmp byte [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.fin], 0
    je .feed_loop

    ; FIN == 1: finalize UTF-8 if Text message (and not compressed/skipped)
    cmp byte [r12 + ws_rx_state.msg_opcode], WS_OP_TEXT
    jne .emit_data_msg
    cmp byte [r12 + ws_rx_state.msg_compressed], 0
    jne .emit_data_msg
    test dword [r12 + ws_rx_state.cfg + ws_rx_config.flags], WS_CFG_SKIP_UTF8
    jnz .emit_data_msg

    lea rdi, [r12 + ws_rx_state.utf8]
    call ws_utf8_finish
    test rax, rax
    js .latch_error

.emit_data_msg:
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_DATA_MSG
    mov al, [r12 + ws_rx_state.msg_opcode]
    mov [r15 + ws_msg_event.opcode], al
    mov byte [r15 + ws_msg_event.fin], 1
    mov al, [r12 + ws_rx_state.msg_rsv1]
    mov [r15 + ws_msg_event.rsv1], al
    mov al, [r12 + ws_rx_state.msg_compressed]
    mov [r15 + ws_msg_event.compressed], al
    mov rax, [r12 + ws_rx_state.data_buf_ptr]
    mov [r15 + ws_msg_event.payload_ptr], rax
    mov rax, [r12 + ws_rx_state.data_buf_len]
    mov [r15 + ws_msg_event.payload_len], rax
    mov rax, [r12 + ws_rx_state.msg_frag_count]
    mov [r15 + ws_msg_event.frag_count], rax
    mov [r15 + ws_msg_event.wire_bytes], rbx

    mov byte [r12 + ws_rx_state.msg_active], 0
    mov rax, rbx
    FN_EPILOGUE 16

; --- Complete Control Frame (Ping / Pong / Close) ---
.complete_ctrl_frame:
    inc qword [r12 + ws_rx_state.frames_rx]
    inc qword [r12 + ws_rx_state.ctrl_rx]
    mov byte [r12 + ws_rx_state.in_ctrl], 0
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_HDR_BASE
    mov byte [r12 + ws_rx_state.hdr_have], 0
    mov byte [r12 + ws_rx_state.hdr_need], 0

    movzx ecx, byte [r12 + ws_rx_state.cur_hdr + ws_frame_hdr.opcode]
    mov [r15 + ws_msg_event.opcode], cl
    mov byte [r15 + ws_msg_event.fin], 1
    lea rax, [r12 + ws_rx_state.ctrl_buf]
    mov [r15 + ws_msg_event.payload_ptr], rax
    mov eax, [r12 + ws_rx_state.ctrl_len]
    mov [r15 + ws_msg_event.payload_len], rax
    mov [r15 + ws_msg_event.wire_bytes], rbx

    cmp ecx, WS_OP_PING
    je .emit_ping
    cmp ecx, WS_OP_PONG
    je .emit_pong

    ; Close frame: validate status code & UTF-8 reason
    lea rdi, [r12 + ws_rx_state.ctrl_buf]
    mov esi, [r12 + ws_rx_state.ctrl_len]
    lea rdx, [rbp + 8]          ; u16 close_code output
    call ws_close_validate_payload
    test rax, rax
    js .latch_error

    mov ax, [rbp + 8]
    mov [r12 + ws_rx_state.last_close_code], ax
    mov [r15 + ws_msg_event.close_code], ax
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_CLOSE

    mov eax, [r12 + ws_rx_state.ctrl_len]
    cmp eax, 2
    jbe .close_done
    lea rcx, [r12 + ws_rx_state.ctrl_buf + 2]
    mov [r15 + ws_msg_event.reason_ptr], rcx
    sub eax, 2
    mov [r15 + ws_msg_event.reason_len], rax

.close_done:
    mov rax, rbx
    FN_EPILOGUE 16

.emit_ping:
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_PING
    mov rax, rbx
    FN_EPILOGUE 16

.emit_pong:
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_PONG
    mov rax, rbx
    FN_EPILOGUE 16

.ret_need_more:
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_NEED_MORE
    mov [r15 + ws_msg_event.wire_bytes], rbx
    mov rax, rbx
    FN_EPILOGUE 16

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    jmp .latch_error

.too_large_err:
    mov rax, AEGIS_ERR_TOO_LARGE
    jmp .latch_error

.overflow_err:
    mov rax, AEGIS_ERR_OVERFLOW
    jmp .latch_error

.latch_error:
    mov r13, rax                ; save negative error code
    mov dword [r12 + ws_rx_state.wire_stage], WS_STAGE_ERROR
    mov [r12 + ws_rx_state.last_status], r13d
    mov rdi, r13
    call ws_frame_status_to_close_code
    mov [r12 + ws_rx_state.last_err_code], ax

    mov dword [r15 + ws_msg_event.event_type], WS_EVT_ERROR
    mov [r15 + ws_msg_event.err_status], r13d
    mov [r15 + ws_msg_event.close_code], ax
    mov [r15 + ws_msg_event.wire_bytes], rbx
    mov rax, r13
    FN_EPILOGUE 16

.sticky_err:
    movsxd rax, dword [r12 + ws_rx_state.last_status]
    mov [r15 + ws_msg_event.err_status], eax
    mov ax, [r12 + ws_rx_state.last_err_code]
    mov [r15 + ws_msg_event.close_code], ax
    mov dword [r15 + ws_msg_event.event_type], WS_EVT_ERROR
    mov [r15 + ws_msg_event.wire_bytes], rbx
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; ws_rx_is_error(rdi=const ws_rx_state*) -> rax = 1 if latched error else 0
; Purpose:   Checks if the receiver is in WS_STAGE_ERROR.
; Inputs:    rdi = const ws_rx_state*
; Return:    rax = 1 if in error state, else 0.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_rx_is_error:
    xor eax, eax
    test rdi, rdi
    jz .done
    cmp dword [rdi + ws_rx_state.wire_stage], WS_STAGE_ERROR
    sete al
.done:
    ret

; ----------------------------------------------------------------------------
; ws_rx_get_last_error(rdi=const ws_rx_state*, rsi=u16* out_close_code) -> rax
; Purpose:   Returns the latched negative aegis_status and optional RFC 6455
;            Close code for the receiver's last error.
; Inputs:    rdi = const ws_rx_state*
;            rsi = optional u16* to receive suggested Close code
; Return:    rax = last_status (0 if no error, < 0 if error), or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_rx_get_last_error:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .no_out
    mov cx, [rdi + ws_rx_state.last_err_code]
    mov [rsi], cx
.no_out:
    movsxd rax, dword [rdi + ws_rx_state.last_status]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_rx_peek_cur_hdr(rdi=const ws_rx_state*, rsi=ws_frame_hdr*) -> rax
; Purpose:   Copies the currently active ws_frame_hdr into out_hdr.
; Inputs:    rdi = const ws_rx_state*, rsi = ws_frame_hdr* (64 bytes)
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_rx_peek_cur_hdr:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    lea rcx, [rdi + ws_rx_state.cur_hdr]
    mov rdi, rsi
    mov rsi, rcx
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memcpy
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
