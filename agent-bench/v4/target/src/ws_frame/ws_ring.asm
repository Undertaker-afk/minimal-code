; ============================================================================
; src/ws_frame/ws_ring.asm — Ring Buffer & Slice Adapters for ws_frame
; ============================================================================
; Bridges AegisWS core data structures (`aegis_ring`, `aegis_slice`) with
; the streaming WebSocket receiver and wire header decoder:
;   - `ws_rx_feed_ring`: streams bytes from an `aegis_ring` into `ws_rx_feed`,
;     consuming exact bytes processed even across ring wrap-around boundaries
;   - `ws_rx_feed_slice`: feeds an `aegis_slice` into `ws_rx_feed`
;   - `ws_wire_decode_ring_hdr`: non-destructive peek-decode of 2..14B header
; ============================================================================
default rel

%include "ws_frame.inc"

extern aegis_memset
extern aegis_ring_avail_read
extern aegis_ring_avail_write
extern aegis_ring_peek
extern aegis_ring_consume
extern aegis_ring_write
extern ws_rx_feed
extern ws_wire_decode_hdr
extern ws_wire_hdr_size
extern ws_wire_encode_ctrl
extern ws_tx_write_chunk
extern ws_tx_build_frame_to_ring
extern ws_tx_frag_plan
extern ws_frame_is_data_opcode

section .text
global ws_rx_feed_ring
global ws_rx_feed_slice
global ws_rx_feed_buf
global ws_wire_decode_ring_hdr
global ws_tx_write_to_ring
global ws_tx_send_fragmented_to_ring
global ws_tx_build_ping

; ----------------------------------------------------------------------------
; ws_rx_feed_ring(rdi=ws_rx_state*, rsi=aegis_ring*, rdx=ws_msg_event*) -> rax
; Purpose:   Feeds available bytes from an aegis_ring into ws_rx_feed until
;            either a frame/message/error event is produced or the ring is
;            exhausted (WS_EVT_NEED_MORE). Consumes exact wire_bytes from ring.
; Inputs:    rdi = ws_rx_state*
;            rsi = aegis_ring*
;            rdx = output ws_msg_event*
; Return:    rax >= 0: total wire bytes consumed from ring
;            rax <  0: negative aegis_status on WS_EVT_ERROR (or AEGIS_ERR_INVAL)
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 512 (512-byte chunk scratch buffer for ring peek).
; ----------------------------------------------------------------------------
ws_rx_feed_ring:
    FN_PROLOGUE 512
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi                ; rx*
    mov r13, rsi                ; ring*
    mov r14, rdx                ; evt*
    xor r15, r15                ; total_consumed = 0

    ; Initialize event to NEED_MORE in case ring is initially empty
    mov rdi, r14
    xor esi, esi
    mov rdx, WS_MSG_EVENT_SIZE
    call aegis_memset
    mov dword [r14 + ws_msg_event.event_type], WS_EVT_NEED_MORE

.ring_loop:
    mov rdi, r13
    call aegis_ring_avail_read
    test rax, rax
    jz .check_empty_feed

    ; chunk = min(avail, 512)
    mov rbx, 512
    cmp rax, rbx
    cmovb rbx, rax

    ; Peek chunk into stack buffer [rbp]
    mov rdi, r13
    mov rsi, rbp
    mov rdx, rbx
    xor ecx, ecx                ; offset = 0
    call aegis_ring_peek
    test rax, rax
    jle .done_ok
    mov rbx, rax                ; actual peeked

    ; Feed chunk into ws_rx_feed
    mov rdi, r12
    mov rsi, rbp
    mov rdx, rbx
    mov rcx, r14
    call ws_rx_feed

    ; Consume evt->wire_bytes from ring regardless of success or error
    mov r8, [r14 + ws_msg_event.wire_bytes]
    test r8, r8
    jz .after_consume
    add r15, r8

    push rax                    ; save ws_rx_feed return value (16B? wait: keep 16B aligned)
    sub rsp, 8
    mov rdi, r13
    mov rsi, r8
    call aegis_ring_consume
    add rsp, 8
    pop rax

.after_consume:
    test rax, rax
    js .ret_err

    ; If an event other than NEED_MORE was produced, stop and return
    cmp dword [r14 + ws_msg_event.event_type], WS_EVT_NEED_MORE
    jne .done_ok
    jmp .ring_loop

.check_empty_feed:
    ; Even if ring is empty, call ws_rx_feed(rx, NULL, 0, evt) once if
    ; nothing was fed yet, so sticky errors are surfaced properly.
    test r15, r15
    jnz .done_ok
    mov rdi, r12
    xor esi, esi
    xor edx, edx
    mov rcx, r14
    call ws_rx_feed
    test rax, rax
    js .ret_err

.done_ok:
    mov [r14 + ws_msg_event.wire_bytes], r15
    mov rax, r15
    FN_EPILOGUE 512

.ret_err:
    mov [r14 + ws_msg_event.wire_bytes], r15
    FN_EPILOGUE 512

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 512

; ----------------------------------------------------------------------------
; ws_rx_feed_slice(rdi=ws_rx_state*, rsi=const aegis_slice*, rdx=ws_msg_event*) -> rax
; Purpose:   Feeds an aegis_slice into ws_rx_feed.
; Inputs:    rdi = ws_rx_state*
;            rsi = const aegis_slice* (16 bytes: ptr, len)
;            rdx = output ws_msg_event*
; Return:    rax >= 0: wire bytes consumed, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     Leaf tail-call to ws_rx_feed.
; ----------------------------------------------------------------------------
ws_rx_feed_slice:
    test rsi, rsi
    jz .inval
    mov rcx, rdx                ; evt*
    mov rdx, [rsi + aegis_slice.len]
    mov rsi, [rsi + aegis_slice.ptr]
    jmp ws_rx_feed
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_wire_decode_ring_hdr(rdi=const aegis_ring*, rsi=ws_frame_hdr*, rdx=const ws_rx_config*) -> rax
; Purpose:   Non-destructively peeks up to 14 bytes from an aegis_ring and
;            decodes the RFC 6455 frame header without consuming ring bytes.
; Inputs:    rdi = aegis_ring*
;            rsi = output ws_frame_hdr*
;            rdx = optional const ws_rx_config* (may be NULL)
; Return:    rax = decoded header length (2..14) on success,
;                  AEGIS_ERR_AGAIN (-3) if ring has fewer bytes than needed,
;                  or negative AEGIS_ERR_* on protocol/size error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16 (16-byte header peek buffer).
; ----------------------------------------------------------------------------
ws_wire_decode_ring_hdr:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rsi                ; hdr*
    mov r13, rdx                ; cfg*

    ; Peek up to 14 bytes at offset 0
    mov rsi, rbp
    mov rdx, WS_MAX_HDR_LEN
    xor ecx, ecx
    call aegis_ring_peek
    test rax, rax
    js .ret_err
    jz .need_more

    mov rdi, rbp
    mov rsi, rax
    mov rdx, r12
    mov rcx, r13
    call ws_wire_decode_hdr
    FN_EPILOGUE 16

.need_more:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; ws_rx_feed_buf(rdi=ws_rx_state*, rsi=const aegis_buf*, rdx=ws_msg_event*) -> rax
; Purpose:   Feeds an aegis_buf into ws_rx_feed.
; Inputs:    rdi = ws_rx_state*
;            rsi = const aegis_buf* (32 bytes: ptr, len, cap, flags)
;            rdx = output ws_msg_event*
; Return:    rax >= 0: wire bytes consumed, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     Leaf tail-call to ws_rx_feed.
; ----------------------------------------------------------------------------
ws_rx_feed_buf:
    test rsi, rsi
    jz .inval
    mov rcx, rdx                ; evt*
    mov rdx, [rsi + aegis_buf.len]
    mov rsi, [rsi + aegis_buf.ptr]
    jmp ws_rx_feed
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_tx_build_ping(rdi=payload_ptr, rsi=payload_len, rdx=out_buf, rcx=out_cap, r8=mask4_ptr) -> rax
; Purpose:   Builds an RFC 6455 §5.5.2 Ping frame.
; Inputs:    rdi = payload_ptr (may be NULL iff payload_len == 0)
;            rsi = payload_len (0..125)
;            rdx = out_buf
;            rcx = out_cap
;            r8  = optional 4-byte mask key pointer (NULL = unmasked)
; Return:    rax = total wire bytes written, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     Leaf tail-call to ws_wire_encode_ctrl.
; ----------------------------------------------------------------------------
ws_tx_build_ping:
    mov r9, r8                  ; mask4_ptr
    mov r8, rcx                 ; out_cap
    mov rcx, rdx                ; out_buf
    mov rdx, rsi                ; payload_len
    mov rsi, rdi                ; payload_ptr
    mov edi, WS_OP_PING
    jmp ws_wire_encode_ctrl

; ----------------------------------------------------------------------------
; ws_tx_write_to_ring(rdi=ws_stream_tx*, rsi=aegis_ring*) -> rax = bytes_written
; Purpose:   Streams bytes from an initialized ws_stream_tx into an aegis_ring
;            up to the ring's available write capacity.
; Inputs:    rdi = ws_stream_tx*
;            rsi = aegis_ring*
; Return:    rax >= 0: total bytes written to ring, or negative AEGIS_ERR_*.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 256 (256-byte staging buffer).
; ----------------------------------------------------------------------------
ws_tx_write_to_ring:
    FN_PROLOGUE 256
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; tx*
    mov r13, rsi                ; ring*
    xor r14, r14                ; total_written = 0

.tx_ring_loop:
    cmp byte [r12 + ws_stream_tx.done], 0
    jne .done

    mov rdi, r13
    call aegis_ring_avail_write
    test rax, rax
    jz .done

    mov rbx, 256
    cmp rax, rbx
    cmovb rbx, rax              ; chunk_cap = min(avail_write, 256)

    mov rdi, r12
    mov rsi, rbp
    mov rdx, rbx
    call ws_tx_write_chunk
    test rax, rax
    js .ret_err
    jz .done
    mov r15, rax                ; bytes_produced

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r15
    call aegis_ring_write
    test rax, rax
    js .ret_err
    add r14, rax
    cmp rax, r15
    jb .done
    jmp .tx_ring_loop

.done:
    mov rax, r14
    FN_EPILOGUE 256

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 256

; ----------------------------------------------------------------------------
; ws_tx_send_fragmented_to_ring(rdi=opcode, rsi=payload, rdx=len, rcx=max_frag, r8=ring*, r9=mask4_ptr) -> rax
; Purpose:   Atomically fragments and emits a Text/Binary message into an
;            aegis_ring using fragments of at most max_frag bytes each.
;            First fragment uses `opcode` (WS_OP_TEXT or WS_OP_BINARY);
;            subsequent fragments use WS_OP_CONT; final fragment sets FIN=1.
; Inputs:    rdi = WS_OP_TEXT (1) or WS_OP_BINARY (2)
;            rsi = payload pointer (may be NULL iff len == 0)
;            rdx = total payload length
;            rcx = max_frag_len (> 0)
;            r8  = destination aegis_ring*
;            r9  = optional 4-byte mask key pointer (NULL = unmasked)
; Return:    rax = total wire bytes written to ring,
;                  AEGIS_ERR_AGAIN (-3) if ring lacks space for all fragments,
;                  or negative AEGIS_ERR_* on invalid arguments.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 80 (48B ws_tx_frame_spec + 32B saved args/totals).
; ----------------------------------------------------------------------------
ws_tx_send_fragmented_to_ring:
    FN_PROLOGUE 80
    test r8, r8
    jz .inval
    test rcx, rcx
    jz .inval
    test rdx, rdx
    jz .len_ok
    test rsi, rsi
    jz .inval

.len_ok:
    ; Validate opcode is WS_OP_TEXT or WS_OP_BINARY
    cmp rdi, WS_OP_TEXT
    je .op_ok
    cmp rdi, WS_OP_BINARY
    jne .proto_err

.op_ok:
    mov [rbp + 48], rdi         ; initial opcode
    mov [rbp + 56], r9          ; mask4_ptr
    mov [rbp + 72], rdx         ; original payload_len
    mov r12, rsi                ; payload_ptr
    mov r13, rdx                ; remaining payload_len
    mov r14, rcx                ; max_frag_len
    mov r15, r8                 ; ring*

    ; First pass: compute exact total wire bytes for atomic ring space check
    mov rbx, r13                ; total_wire = payload_len
    test r13, r13
    jnz .size_loop
    ; Empty message: 1 frame of 0 bytes
    xor edi, edi
    mov rsi, [rbp + 56]
    call ws_wire_hdr_size
    add rbx, rax
    jmp .check_ring_space

.size_loop:
    mov rdi, r14
    cmp r13, r14
    cmovb rdi, r13              ; chunk = min(rem, max_frag)
    mov rsi, [rbp + 56]
    call ws_wire_hdr_size
    test rax, rax
    js .ret_err
    add rbx, rax
    jc .again

    mov rdi, r14
    cmp r13, r14
    cmovb rdi, r13
    sub r13, rdi
    jnz .size_loop

    ; Restore r13 = original payload_len from [rbp + 64]
.check_ring_space:
    mov [rbp + 64], rbx         ; save expected total_wire
    mov rdi, r15
    call aegis_ring_avail_write
    cmp rax, [rbp + 64]
    jb .again

    ; Restore remaining payload_len (recompute? wait: we didn't save original rdx!
    ; Let's compute original payload_len = total_wire? No, we should save rdx!)
    jmp .emit_start

.emit_start:
    ; Note: r13 was zeroed in .size_loop! Let's save rdx at [rbp + 72] before .size_loop.
    ; (See below — we'll place [rbp + 72] save right at .op_ok!)
    xor rbx, rbx                ; total_written = 0
    mov r13, [rbp + 72]         ; remaining = original len
    xor r8d, r8d                ; frag_idx = 0

.emit_loop:
    ; chunk_len = min(remaining, max_frag_len)
    mov r9, r14
    cmp r13, r14
    cmovb r9, r13

    ; Zero ws_tx_frame_spec at [rbp]
    mov [rbp + 64], r8
    mov [rbp + 72], r9
    mov rdi, rbp
    xor esi, esi
    mov rdx, WS_TX_FRAME_SPEC_SIZE
    call aegis_memset
    mov r8, [rbp + 64]
    mov r9, [rbp + 72]

    mov [rbp + ws_tx_frame_spec.payload_ptr], r12
    mov [rbp + ws_tx_frame_spec.payload_len], r9

    ; opcode = (frag_idx == 0) ? initial_opcode : WS_OP_CONT
    test r8, r8
    jnz .cont_op
    mov al, [rbp + 48]
    jmp .set_op
.cont_op:
    mov al, WS_OP_CONT
.set_op:
    mov [rbp + ws_tx_frame_spec.opcode], al

    ; fin = (remaining == chunk_len) ? 1 : 0
    cmp r13, r9
    sete al
    mov [rbp + ws_tx_frame_spec.fin], al

    ; mask settings
    mov rcx, [rbp + 56]
    test rcx, rcx
    jz .unmasked_frag
    mov byte [rbp + ws_tx_frame_spec.masked], 1
    mov eax, [rcx]
    mov [rbp + ws_tx_frame_spec.mask_key], eax
.unmasked_frag:

    mov [rbp + 64], r8
    mov [rbp + 72], r9
    mov rdi, rbp
    mov rsi, r15
    call ws_tx_build_frame_to_ring
    test rax, rax
    js .ret_err
    add rbx, rax

    mov r8, [rbp + 64]
    mov r9, [rbp + 72]
    inc r8
    add r12, r9
    sub r13, r9
    jnz .emit_loop

    mov rax, rbx
    FN_EPILOGUE 80

.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 80

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 80

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 80
