; ============================================================================
; src/server_mux/backpressure.asm — RFC 6455 framing & slow-client eviction
; ============================================================================
; Implements RFC 6455 server-to-client WebSocket frame & Close encoding,
; outbound ring high-water checking, and isolated slow-client eviction:
; when a subscriber exceeds high_water or lacks ring space during broadcast,
; ONLY that subscriber is transitioned to CLOSING (with Close 1008 or HARD_DROP)
; and unsubscribed cleanly without stalling or corrupting healthy peers.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_session_lookup
extern mux_session_begin_close
extern mux_session_touch_tx
extern mux_room_unsubscribe_all
extern aegis_ring_is_high_water
extern aegis_ring_avail_write
extern aegis_ring_write
extern aegis_memcpy

section .text
global mux_ws_encode_frame
global mux_ws_encode_close
global mux_bp_check_ring
global mux_bp_evict_slow
global mux_bp_enqueue_raw
global mux_bp_enqueue_frame

; ----------------------------------------------------------------------------
; mux_ws_encode_frame(rdi=dst, rsi=dst_cap, rdx=opcode, rcx=payload_ptr,
;                     r8=payload_len) -> rax = encoded_len or <0
; Purpose : Encode a single unmasked server-to-client RFC 6455 WebSocket frame
;           (FIN=1) into dst.
; Inputs  : rdi = dst buffer
;           rsi = dst capacity in bytes
;           rdx = WS_OP_* opcode (0..15)
;           rcx = payload pointer (may be NULL if payload_len == 0)
;           r8  = payload length in bytes
; Return  : rax = total encoded frame bytes, or AEGIS_ERR_INVAL / TOO_LARGE
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ws_encode_frame:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test r8, r8
    jz .len_ok
    test rcx, rcx
    jz .inval
.len_ok:
    mov r12, rdi                ; dst
    mov r13, rsi                ; dst_cap
    mov r14, rcx                ; payload_ptr
    mov r15, r8                 ; payload_len

    ; Compute header length: 2, 4, or 10
    cmp r15, 125
    jbe .hdr2
    cmp r15, 65535
    jbe .hdr4
    mov ebx, 10
    jmp .check_cap
.hdr2:
    mov ebx, 2
    jmp .check_cap
.hdr4:
    mov ebx, 4

.check_cap:
    mov rax, rbx
    add rax, r15
    jc .too_large
    cmp rax, r13
    ja .too_large

    ; Byte 0: FIN (0x80) | (opcode & 0x0F)
    and edx, 0x0F
    or edx, 0x80
    mov [r12], dl

    cmp ebx, 2
    je .enc_len2
    cmp ebx, 4
    je .enc_len4

    ; 64-bit extended payload length (127 + big-endian u64)
    mov byte [r12 + 1], 127
    mov rax, r15
    bswap rax
    mov [r12 + 2], rax
    jmp .copy_payload

.enc_len2:
    mov [r12 + 1], r15b
    jmp .copy_payload

.enc_len4:
    mov byte [r12 + 1], 126
    mov eax, r15d
    xchg al, ah
    mov [r12 + 2], ax

.copy_payload:
    test r15, r15
    jz .done
    lea rdi, [r12 + rbx]
    mov rsi, r14
    mov rdx, r15
    call aegis_memcpy

.done:
    lea rax, [rbx + r15]
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.too_large:
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ws_encode_close(rdi=dst, rsi=dst_cap, edx=close_code, rcx=reason_ptr,
;                     r8=reason_len) -> rax = encoded_len or <0
; Purpose : Encode an RFC 6455 WS_OP_CLOSE control frame with 2-byte big-endian
;           status code and optional reason string (max 123 bytes).
; Inputs  : rdi = dst, rsi = dst_cap, edx = close_code, rcx = reason_ptr,
;           r8 = reason_len
; Return  : rax = encoded_len (4 + reason_len) or <0
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ws_encode_close:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp r8, 123
    ja .too_large
    test r8, r8
    jz .cap_check
    test rcx, rcx
    jz .inval

.cap_check:
    lea rax, [r8 + 4]
    cmp rax, rsi
    ja .too_large

    mov r12, rdi                ; dst
    mov r13, rcx                ; reason_ptr
    mov r14, r8                 ; reason_len

    mov byte [r12 + 0], (0x80 | WS_OP_CLOSE)
    lea eax, [r14d + 2]
    mov [r12 + 1], al
    mov eax, edx
    xchg al, ah
    mov [r12 + 2], ax

    test r14, r14
    jz .done
    lea rdi, [r12 + 4]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy

.done:
    lea rax, [r14 + 4]
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.too_large:
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_bp_check_ring(rdi=ring*, rsi=needed_bytes) -> rax = AEGIS_OK or <0
; Purpose : Check whether an outbound ring is below high_water and has at
;           least needed_bytes of contiguous/circular free space.
; Inputs  : rdi = aegis_ring*, rsi = needed_bytes
; Return  : rax = AEGIS_OK (0), AEGIS_ERR_BACKPRESSURE, or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdi
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_bp_check_ring:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rsi

    call aegis_ring_is_high_water
    test rax, rax
    jnz .bp

    mov rdi, r12
    call aegis_ring_avail_write
    cmp rax, r13
    jb .bp

    xor eax, eax
    FN_EPILOGUE 0

.bp:
    mov rax, AEGIS_ERR_BACKPRESSURE
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_bp_evict_slow(rdi=ctx*, rsi=conn_id, edx=close_code) -> rax = status
; Purpose : Isolate and evict a single slow/overloaded subscriber:
;           transition ONLY that connection to CLOSING, enqueue a Close 1008
;           (or mark HARD_DROP if TX ring cannot fit 4 bytes), and unsubscribe
;           it from all rooms. Never affects healthy peers.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, edx = close_code (0 -> 1008)
; Return  : rax = AEGIS_OK or AEGIS_ERR_NOT_FOUND / AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes local close-frame buffer (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_bp_evict_slow:
    FN_PROLOGUE 16
    call mux_validate_ctx
    test rax, rax
    jnz .inval

    mov r12, rdi                ; ctx
    mov r13, rsi                ; conn_id
    mov r14d, edx               ; close_code
    test r14d, r14d
    jnz .lookup
    mov r14d, WS_CLOSE_POLICY_VIOLATION

.lookup:
    mov rdi, r12
    mov rsi, r13
    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r15, rax                ; r15 = conn*

    mov eax, [r15 + mux_conn.state]
    cmp eax, MUX_STATE_DEAD
    je .ok
    cmp eax, MUX_STATE_FREE
    je .ok

    ; Transition to CLOSING (idempotent if already CLOSING)
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call mux_session_begin_close

    ; Enqueue Close control frame once if space allows; otherwise HARD_DROP
    test dword [r15 + mux_conn.flags], MUX_CONN_F_CLOSE_SENT
    jnz .unsub

    lea rdi, [r15 + mux_conn.tx_ring]
    call aegis_ring_avail_write
    cmp rax, 4
    jb .mark_hard_drop

    lea rdi, [rbp + 0]          ; 16B local buffer
    mov esi, 16
    mov edx, r14d
    xor ecx, ecx
    xor r8d, r8d
    call mux_ws_encode_close
    test rax, rax
    js .mark_hard_drop

    lea rdi, [r15 + mux_conn.tx_ring]
    lea rsi, [rbp + 0]
    mov rdx, rax
    call aegis_ring_write
    or dword [r15 + mux_conn.flags], (MUX_CONN_F_CLOSE_SENT | MUX_CONN_F_WANT_WRITE)
    jmp .unsub

.mark_hard_drop:
    or dword [r15 + mux_conn.flags], MUX_CONN_F_HARD_DROP

.unsub:
    mov rdi, r12
    mov rsi, r13
    call mux_room_unsubscribe_all

    inc qword [r12 + mux_ctx.stats + mux_stats.backpressure_evicts]

    ; Invoke optional on_close(ctx, conn, close_code) hook
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .ok
    mov rcx, [rax + mux_dispatch_vtable.on_close]
    test rcx, rcx
    jz .ok
    mov rdi, r12
    mov rsi, r15
    mov edx, r14d
    call rcx

.ok:
    xor eax, eax
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_bp_enqueue_raw(rdi=ctx*, rsi=conn*, rdx=data_ptr, rcx=data_len)
;                   -> rax = bytes_written or <0
; Purpose : Enqueue raw encoded bytes onto a connection's TX ring if below
;           high_water and sufficient space exists; otherwise evict slow peer.
; Inputs  : rdi = mux_ctx*, rsi = mux_conn*, rdx = data_ptr, rcx = data_len
; Return  : rax = data_len on success, or AEGIS_ERR_BACKPRESSURE / CLOSED / INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_bp_enqueue_raw:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .zero
    test rdx, rdx
    jz .inval

    mov r12, rdi                ; ctx
    mov r13, rsi                ; conn*
    mov r14, rdx                ; data_ptr
    mov r15, rcx                ; data_len

    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_CLOSING
    jae .closed
    cmp eax, MUX_STATE_FREE
    je .closed

    lea rdi, [r13 + mux_conn.tx_ring]
    mov rsi, r15
    call mux_bp_check_ring
    test rax, rax
    jnz .evict

    lea rdi, [r13 + mux_conn.tx_ring]
    mov rsi, r14
    mov rdx, r15
    call aegis_ring_write
    cmp rax, r15
    jne .evict

    or dword [r13 + mux_conn.flags], MUX_CONN_F_WANT_WRITE

    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    mov rdx, r15
    call mux_session_touch_tx

    mov rax, r15
    FN_EPILOGUE 0

.evict:
    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    mov edx, WS_CLOSE_POLICY_VIOLATION
    call mux_bp_evict_slow
    mov rax, AEGIS_ERR_BACKPRESSURE
    FN_EPILOGUE 0

.zero:
    xor eax, eax
    FN_EPILOGUE 0
.closed:
    mov rax, AEGIS_ERR_CLOSED
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_bp_enqueue_frame(rdi=ctx*, rsi=conn*, rdx=opcode, rcx=payload_ptr,
;                      r8=payload_len) -> rax = encoded_len or <0
; Purpose : Encode a WebSocket frame (using dispatch.on_ws_tx_encode if set,
;           or built-in mux_ws_encode_frame) into ctx.scratch_buf and enqueue
;           it into conn.tx_ring with isolated backpressure checking.
; Inputs  : rdi = mux_ctx*, rsi = mux_conn*, rdx = opcode, rcx = payload_ptr,
;           r8 = payload_len
; Return  : rax = encoded_len on success, or negative AEGIS_ERR_*
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes local alignment/save (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_bp_enqueue_frame:
    FN_PROLOGUE 16
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; ctx
    mov r13, rsi                ; conn*
    mov r14, rdx                ; opcode
    mov r15, rcx                ; payload_ptr
    mov [rbp + 0], r8           ; payload_len

    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_CLOSING
    jae .closed
    cmp eax, MUX_STATE_FREE
    je .closed

    ; Check optional dispatch.on_ws_tx_encode(ctx, conn, op, pt, len, out, cap)
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .builtin_enc
    mov r10, [rax + mux_dispatch_vtable.on_ws_tx_encode]
    test r10, r10
    jz .builtin_enc

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, [rbp + 0]
    mov r9, [r12 + mux_ctx.scratch_buf]
    ; 7th arg (scratch_cap) on stack? Wait: avoid 7th stack arg by checking
    ; scratch_cap >= payload_len + 16 before calling, or use built-in.
    ; Let's pass scratch_cap at [rsp] if hook expects it, keeping 16B aligned:
    sub rsp, 16
    mov r11, [r12 + mux_ctx.scratch_cap]
    mov [rsp], r11
    call r10
    add rsp, 16
    jmp .check_enc

.builtin_enc:
    mov rdi, [r12 + mux_ctx.scratch_buf]
    mov rsi, [r12 + mux_ctx.scratch_cap]
    mov rdx, r14
    mov rcx, r15
    mov r8, [rbp + 0]
    call mux_ws_encode_frame

.check_enc:
    test rax, rax
    js .ret

    mov rdi, r12
    mov rsi, r13
    mov rdx, [r12 + mux_ctx.scratch_buf]
    mov rcx, rax
    call mux_bp_enqueue_raw

.ret:
    FN_EPILOGUE 16
.closed:
    mov rax, AEGIS_ERR_CLOSED
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
