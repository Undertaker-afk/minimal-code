; ============================================================================
; src/ws_frame/ws_tx.asm — Outbound Frame Builder & Incremental TX Writer
; ============================================================================
; Implements outbound RFC 6455 frame serialization:
;   - Incremental streaming frame writer (`ws_tx_init`, `ws_tx_write_chunk`)
;     supporting partial buffer writes and SSE2 masked streaming
;   - `ws_tx_build_pong_from_ping`: RFC 6455 §5.5.3 Pong reply builder
;   - `ws_tx_build_close_frame`: RFC 6455 §5.5.1 Close frame builder with
;     status code & UTF-8 reason validation
;   - `ws_tx_build_frame_to_ring`: atomic ring-buffer frame emitter
;   - `ws_tx_frag_plan`: fragmentation count & chunk size planner
; ============================================================================
default rel

%include "ws_frame.inc"

extern aegis_memset
extern aegis_memcpy
extern aegis_ring_avail_write
extern aegis_ring_write
extern ws_wire_hdr_size
extern ws_wire_encode_hdr
extern ws_wire_encode_ctrl
extern ws_xor_mask
extern ws_xor_mask_copy
extern ws_close_validate_code
extern ws_utf8_validate_buf

section .text
global ws_tx_init
global ws_tx_write_chunk
global ws_tx_build_pong_from_ping
global ws_tx_build_close_frame
global ws_tx_build_frame_to_ring
global ws_tx_frag_plan

; ----------------------------------------------------------------------------
; ws_tx_init(rdi=ws_stream_tx*, rsi=const ws_tx_frame_spec*) -> rax = status
; Purpose:   Initializes an incremental outbound frame serializer from spec.
; Inputs:    rdi = ws_stream_tx* (64 bytes)
;            rsi = const ws_tx_frame_spec* (48 bytes)
; Return:    rax = AEGIS_OK (0) or negative AEGIS_ERR_* on invalid spec.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 64 (stack-allocated ws_frame_hdr).
; ----------------------------------------------------------------------------
ws_tx_init:
    FN_PROLOGUE WS_FRAME_HDR_SIZE
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; tx*
    mov r13, rsi                ; spec*

    ; Validate payload_ptr if payload_len > 0
    mov r14, [r13 + ws_tx_frame_spec.payload_len]
    test r14, r14
    js .proto_err
    jz .zero_tx
    cmp qword [r13 + ws_tx_frame_spec.payload_ptr], 0
    je .inval

.zero_tx:
    mov rdi, r12
    xor esi, esi
    mov rdx, WS_STREAM_TX_SIZE
    call aegis_memset

    ; Build ws_frame_hdr on stack (rbp)
    mov rdi, rbp
    xor esi, esi
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memset

    mov al, [r13 + ws_tx_frame_spec.fin]
    mov [rbp + ws_frame_hdr.fin], al
    mov al, [r13 + ws_tx_frame_spec.rsv1]
    mov [rbp + ws_frame_hdr.rsv1], al
    mov al, [r13 + ws_tx_frame_spec.opcode]
    mov [rbp + ws_frame_hdr.opcode], al
    mov al, [r13 + ws_tx_frame_spec.masked]
    mov [rbp + ws_frame_hdr.masked], al
    mov eax, [r13 + ws_tx_frame_spec.mask_key]
    mov [rbp + ws_frame_hdr.mask_key], eax
    mov [rbp + ws_frame_hdr.payload_len], r14

    ; Encode wire header into tx->hdr_buf (16 bytes)
    mov rdi, rbp
    lea rsi, [r12 + ws_stream_tx.hdr_buf]
    mov rdx, 16
    call ws_wire_encode_hdr
    test rax, rax
    js .ret_err

    mov [r12 + ws_stream_tx.hdr_len], rax
    mov qword [r12 + ws_stream_tx.hdr_sent], 0
    mov rax, [r13 + ws_tx_frame_spec.payload_ptr]
    mov [r12 + ws_stream_tx.payload_ptr], rax
    mov [r12 + ws_stream_tx.payload_len], r14
    mov qword [r12 + ws_stream_tx.payload_sent], 0
    mov eax, [r13 + ws_tx_frame_spec.mask_key]
    mov [r12 + ws_stream_tx.mask_key], eax
    mov al, [r13 + ws_tx_frame_spec.masked]
    mov [r12 + ws_stream_tx.masked], al
    mov al, [r13 + ws_tx_frame_spec.phase_offset]
    and al, 3
    mov [r12 + ws_stream_tx.mask_phase], al
    mov byte [r12 + ws_stream_tx.done], 0

    xor eax, eax
    FN_EPILOGUE WS_FRAME_HDR_SIZE

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE WS_FRAME_HDR_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE WS_FRAME_HDR_SIZE

; ----------------------------------------------------------------------------
; ws_tx_write_chunk(rdi=ws_stream_tx*, rsi=out_buf, rdx=out_cap) -> rax
; Purpose:   Writes the next available chunk of the outbound frame (header
;            then payload, with incremental SSE2 masking if masked) into
;            out_buf[0..out_cap). Sets tx->done = 1 when all bytes are emitted.
; Inputs:    rdi = ws_stream_tx*
;            rsi = destination buffer (may be NULL iff out_cap == 0)
;            rdx = destination capacity
; Return:    rax = bytes written into out_buf (0..out_cap), or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_tx_write_chunk:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .zero_out
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; tx*
    mov r13, rsi                ; out_buf
    mov r14, rdx                ; out_cap
    xor r15, r15                ; written = 0

    cmp byte [r12 + ws_stream_tx.done], 0
    jne .done_ret

    ; 1. Emit remaining header bytes
    mov rax, [r12 + ws_stream_tx.hdr_len]
    mov rcx, [r12 + ws_stream_tx.hdr_sent]
    sub rax, rcx                ; hdr_rem
    jz .emit_payload

    ; take = min(hdr_rem, out_cap)
    cmp rax, r14
    cmova rax, r14
    mov rbx, rax                ; take

    mov rdi, r13
    lea rsi, [r12 + ws_stream_tx.hdr_buf]
    add rsi, rcx
    mov rdx, rbx
    call aegis_memcpy

    add [r12 + ws_stream_tx.hdr_sent], rbx
    add r13, rbx
    sub r14, rbx
    add r15, rbx

    ; Check if header still incomplete or out_cap exhausted
    mov rax, [r12 + ws_stream_tx.hdr_len]
    cmp [r12 + ws_stream_tx.hdr_sent], rax
    jb .done_ret
    test r14, r14
    jz .check_done

.emit_payload:
    mov rax, [r12 + ws_stream_tx.payload_len]
    mov rcx, [r12 + ws_stream_tx.payload_sent]
    sub rax, rcx                ; payload_rem
    jz .mark_done

    ; take = min(payload_rem, out_cap)
    cmp rax, r14
    cmova rax, r14
    mov rbx, rax                ; take

    mov rdi, r13
    mov rsi, [r12 + ws_stream_tx.payload_ptr]
    add rsi, rcx
    mov rdx, rbx
    cmp byte [r12 + ws_stream_tx.masked], 0
    je .unmasked_payload

    mov ecx, [r12 + ws_stream_tx.mask_key]
    movzx r8d, byte [r12 + ws_stream_tx.mask_phase]
    call ws_xor_mask_copy
    test rax, rax
    js .ret_err
    mov [r12 + ws_stream_tx.mask_phase], al
    jmp .advance_payload

.unmasked_payload:
    call aegis_memcpy

.advance_payload:
    add [r12 + ws_stream_tx.payload_sent], rbx
    add r15, rbx

.check_done:
    mov rax, [r12 + ws_stream_tx.hdr_len]
    cmp [r12 + ws_stream_tx.hdr_sent], rax
    jb .done_ret
    mov rax, [r12 + ws_stream_tx.payload_len]
    cmp [r12 + ws_stream_tx.payload_sent], rax
    jb .done_ret

.mark_done:
    mov byte [r12 + ws_stream_tx.done], 1

.done_ret:
    mov rax, r15
    FN_EPILOGUE 0

.zero_out:
    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_tx_build_pong_from_ping(rdi=ping_ptr, rsi=ping_len, rdx=out_buf, rcx=out_cap, r8=mask4_ptr) -> rax
; Purpose:   Builds an RFC 6455 §5.5.3 Pong frame echoing the Ping payload.
; Inputs:    rdi = ping_payload (may be NULL iff ping_len == 0)
;            rsi = ping_len (0..125)
;            rdx = out_buf
;            rcx = out_cap
;            r8  = optional 4-byte mask key pointer (NULL = unmasked server Pong)
; Return:    rax = total wire bytes written, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     Leaf tail-call to ws_wire_encode_ctrl.
; ----------------------------------------------------------------------------
ws_tx_build_pong_from_ping:
    mov r9, r8                  ; mask4_ptr
    mov r8, rcx                 ; out_cap
    mov rcx, rdx                ; out_buf
    mov rdx, rsi                ; payload_len
    mov rsi, rdi                ; payload_ptr
    mov edi, WS_OP_PONG
    jmp ws_wire_encode_ctrl

; ----------------------------------------------------------------------------
; ws_tx_build_close_frame(rdi=code_u16, rsi=reason_ptr, rdx=reason_len, rcx=out_buf, r8=out_cap, r9=mask4_ptr) -> rax
; Purpose:   Builds a validated RFC 6455 §5.5.1 Close frame.
;            If code_u16 == 0 and reason_len == 0, emits a 0-byte Close frame.
;            Otherwise validates code_u16 via ws_close_validate_code, checks
;            reason_len <= 123, validates UTF-8 reason, and encodes BE u16 +
;            reason into out_buf.
; Inputs:    rdi = close status code (0 for empty Close, or valid RFC code)
;            rsi = optional UTF-8 reason string (may be NULL iff reason_len == 0)
;            rdx = reason_len (0..123)
;            rcx = out_buf
;            r8  = out_cap
;            r9  = optional 4-byte mask key pointer (NULL = unmasked)
; Return:    rax = total wire bytes written, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 144 (128B scratch close payload + 16B saved args).
; ----------------------------------------------------------------------------
ws_tx_build_close_frame:
    FN_PROLOGUE 144
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; close_code
    mov r13, rsi                ; reason_ptr
    mov r14, rdx                ; reason_len
    mov r15, rcx                ; out_buf
    mov [rbp + 128], r8         ; out_cap
    mov [rbp + 136], r9         ; mask4_ptr

    ; Empty Close frame if code == 0 and reason_len == 0
    movzx eax, r12w
    test eax, eax
    jnz .has_code
    test r14, r14
    jnz .proto_err              ; cannot send reason without a status code

    mov edi, WS_OP_CLOSE
    xor esi, esi
    xor edx, edx
    mov rcx, r15
    mov r8, [rbp + 128]
    mov r9, [rbp + 136]
    call ws_wire_encode_ctrl
    FN_EPILOGUE 144

.has_code:
    cmp r14, WS_MAX_CLOSE_REASON
    ja .proto_err
    test r14, r14
    jz .validate_code
    test r13, r13
    jz .inval

.validate_code:
    movzx edi, r12w
    call ws_close_validate_code
    test rax, rax
    js .ret_err

    test r14, r14
    jz .assemble_payload
    mov rdi, r13
    mov rsi, r14
    call ws_utf8_validate_buf
    test rax, rax
    js .ret_err

.assemble_payload:
    ; Write 2-byte big-endian close code at rbp[0..1]
    mov eax, r12d
    xchg al, ah
    mov [rbp], ax

    test r14, r14
    jz .emit_ctrl
    lea rdi, [rbp + 2]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy

.emit_ctrl:
    mov edi, WS_OP_CLOSE
    mov rsi, rbp
    lea rdx, [r14 + 2]
    mov rcx, r15
    mov r8, [rbp + 128]
    mov r9, [rbp + 136]
    call ws_wire_encode_ctrl
    FN_EPILOGUE 144

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 144

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 144

; ----------------------------------------------------------------------------
; ws_tx_build_frame_to_ring(rdi=const ws_tx_frame_spec*, rsi=aegis_ring*) -> rax
; Purpose:   Atomically encodes a complete WebSocket frame into an aegis_ring.
;            If free space in the ring is smaller than hdr_len + payload_len,
;            writes nothing and returns AEGIS_ERR_AGAIN.
; Inputs:    rdi = const ws_tx_frame_spec*
;            rsi = aegis_ring*
; Return:    rax = total bytes written into ring,
;                  AEGIS_ERR_AGAIN (-3) if insufficient ring free space,
;                  or negative AEGIS_ERR_* on invalid spec/pointers.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 80 (64B ws_frame_hdr + 16B wire header scratch).
; ----------------------------------------------------------------------------
ws_tx_build_frame_to_ring:
    FN_PROLOGUE 80
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; spec*
    mov r13, rsi                ; ring*
    mov r14, [r12 + ws_tx_frame_spec.payload_len]
    test r14, r14
    js .proto_err
    jz .build_hdr
    cmp qword [r12 + ws_tx_frame_spec.payload_ptr], 0
    je .inval

.build_hdr:
    mov rdi, rbp
    xor esi, esi
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memset

    mov al, [r12 + ws_tx_frame_spec.fin]
    mov [rbp + ws_frame_hdr.fin], al
    mov al, [r12 + ws_tx_frame_spec.rsv1]
    mov [rbp + ws_frame_hdr.rsv1], al
    mov al, [r12 + ws_tx_frame_spec.opcode]
    mov [rbp + ws_frame_hdr.opcode], al
    mov al, [r12 + ws_tx_frame_spec.masked]
    mov [rbp + ws_frame_hdr.masked], al
    mov eax, [r12 + ws_tx_frame_spec.mask_key]
    mov [rbp + ws_frame_hdr.mask_key], eax
    mov [rbp + ws_frame_hdr.payload_len], r14

    ; Encode header into [rbp + 64]
    mov rdi, rbp
    lea rsi, [rbp + 64]
    mov rdx, 16
    call ws_wire_encode_hdr
    test rax, rax
    js .ret_err
    mov rbx, rax                ; rbx = hdr_len

    ; Check atomic space: hdr_len + payload_len <= avail_write
    mov r15, rbx
    add r15, r14
    jc .again                   ; overflow -> cannot fit in ring

    mov rdi, r13
    call aegis_ring_avail_write
    cmp rax, r15
    jb .again

    ; Write header into ring
    mov rdi, r13
    lea rsi, [rbp + 64]
    mov rdx, rbx
    call aegis_ring_write
    cmp rax, rbx
    jne .io_err

    test r14, r14
    jz .done

    ; If unmasked, write payload directly to ring
    cmp byte [r12 + ws_tx_frame_spec.masked], 0
    jne .write_masked_payload

    mov rdi, r13
    mov rsi, [r12 + ws_tx_frame_spec.payload_ptr]
    mov rdx, r14
    call aegis_ring_write
    cmp rax, r14
    jne .io_err
    jmp .done

.write_masked_payload:
    ; Mask in 64-byte chunks into [rbp] (ws_frame_hdr is no longer needed)
    ; Keep mask_phase in callee-saved r14 across aegis_ring_write calls.
    mov r8, [r12 + ws_tx_frame_spec.payload_ptr]
    mov r9, r14                 ; remaining
    movzx r14d, byte [r12 + ws_tx_frame_spec.phase_offset]
.mask_chunk_loop:
    test r9, r9
    jz .done
    mov r11, 64
    cmp r9, r11
    cmovb r11, r9               ; chunk = min(remaining, 64)

    mov [rbp + 64], r8
    mov [rbp + 72], r9
    mov rbx, r11

    mov rdi, rbp
    mov rsi, r8
    mov rdx, r11
    mov ecx, [r12 + ws_tx_frame_spec.mask_key]
    mov r8, r14
    call ws_xor_mask_copy
    test rax, rax
    js .ret_err
    mov r14, rax                ; updated phase (preserved in r14)

    mov rdi, r13
    mov rsi, rbp
    mov rdx, rbx
    call aegis_ring_write
    cmp rax, rbx
    jne .io_err

    mov r8, [rbp + 64]
    mov r9, [rbp + 72]
    add r8, rbx
    sub r9, rbx
    jmp .mask_chunk_loop

.done:
    mov rax, r15                ; total bytes written
    FN_EPILOGUE 80

.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 80

.io_err:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 80

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 80

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 80

; ----------------------------------------------------------------------------
; ws_tx_frag_plan(rdi=total_len, rsi=max_frag_len, rdx=out_frag_count*) -> rax
; Purpose:   Calculates how many WebSocket fragments are required to transmit
;            total_len bytes with a maximum fragment payload of max_frag_len.
; Inputs:    rdi = total message byte length
;            rsi = max payload bytes per fragment (must be > 0)
;            rdx = optional pointer to u64 to receive fragment count
; Return:    rax = fragment count (>= 1), or AEGIS_ERR_INVAL if max_frag_len == 0.
; Clobbers:  rax, rcx, rdx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_tx_frag_plan:
    test rsi, rsi
    jz .inval
    mov r8, rdx                 ; save out_frag_count*

    test rdi, rdi
    jnz .calc
    mov rax, 1                  ; empty message still takes 1 frame
    jmp .store

.calc:
    ; ceil(total_len / max_frag_len) without overflow:
    ; (total_len - 1) / max_frag_len + 1
    lea rax, [rdi - 1]
    xor edx, edx
    div rsi
    inc rax

.store:
    test r8, r8
    jz .done
    mov [r8], rax
.done:
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
