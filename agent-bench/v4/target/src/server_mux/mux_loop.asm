; ============================================================================
; src/server_mux/mux_loop.asm — Deterministic event-loop tick dispatcher
; ============================================================================
; mux_step() consumes a batch of readiness / frame events, advances every
; connection through TCP_INIT -> TLS_HS -> WS_UPGRADE -> ACTIVE, applies rate
; limits and ACLs, routes frames (room publish, relay bridge, protocol hook),
; enforces handshake / idle / pong / token-expiry deadlines, and finally emits
; socket action descriptors (WANT_READ / WANT_WRITE / CLOSE_FD / SOFT_WARN)
; that an in-memory test harness or the live TCP loop executes identically.
;
; Nothing here touches the OS: time comes from ctx.env_cbs.clock_ns, bytes come
; in through events, bytes go out through each connection's tx_ring.
;
; Event contract (mux_event):
;   ACCEPT      param0 = fd, param1 = user_ctx, flags = MUX_CONN_F_* initial
;               flags; the new conn_id is written back to event.conn_id.
;   READ_READY  conn_id, data_ptr/data_len = raw bytes appended to rx_ring.
;   WRITE_READY conn_id; data_len = bytes the caller flushed (no hook) or
;               param0 = max chunk to hand to dispatch.on_flush_tx.
;   RX_FRAME    conn_id, flags = WS_OP_*, data_ptr/data_len = unmasked payload,
;               param0 != 0 -> exclude sender, param1 = aegis_slice* room name
;               (0 -> bridge relay or dispatch.on_ws_rx_frame).
;   ERR / HUP   conn_id; connection is hard-dropped.
;   TICK        runs mux_check_timeouts.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_now_ns
extern mux_session_alloc
extern mux_session_lookup
extern mux_session_transition
extern mux_session_begin_close
extern mux_session_free
extern mux_session_touch_rx
extern mux_room_lookup
extern mux_room_broadcast
extern mux_room_unsubscribe_all
extern mux_bridge_relay
extern mux_bridge_unpair
extern mux_acl_check
extern mux_ratelimit_check_conn
extern mux_ratelimit_check_room
extern mux_bp_enqueue_frame
extern mux_ws_encode_close
extern aegis_ring_write
extern aegis_ring_peek
extern aegis_ring_consume
extern aegis_ring_avail_write

section .text
global mux_step
global mux_check_timeouts
global mux_collect_actions
global mux_drive_handshake
global mux_close_conn

; conn_ptr dst, idx — dst = ctx.conns + idx * MUX_CONN_SIZE (ctx in r12)
%macro CONN_PTR 2
    imul %1, %2, MUX_CONN_SIZE
    add %1, [r12 + mux_ctx.conns]
%endmacro

; ----------------------------------------------------------------------------
; _emit(rdi=ctx*, esi=kind, edx=code, rcx=conn_id, r8=fd, r9=arg)
;      -> rax = 0 or AEGIS_ERR_NOMEM when the action buffer is full/absent
; Clobbers: rax, r10
; ----------------------------------------------------------------------------
_emit:
    mov rax, [rdi + MUX_EMIT_N]
    cmp rax, [rdi + MUX_EMIT_CAP]
    jae .full
    mov r10, [rdi + MUX_EMIT_PTR]
    test r10, r10
    jz .full
    shl rax, 5                  ; * MUX_ACTION_SIZE
    add r10, rax
    mov [r10 + mux_action.kind], esi
    mov [r10 + mux_action.code], edx
    mov [r10 + mux_action.conn_id], rcx
    mov [r10 + mux_action.fd], r8
    mov [r10 + mux_action.arg], r9
    inc qword [rdi + MUX_EMIT_N]
    xor eax, eax
    ret
.full:
    mov rax, AEGIS_ERR_NOMEM
    ret

; ----------------------------------------------------------------------------
; mux_close_conn(rdi=ctx*, rsi=conn*, edx=close_code, ecx=hard)
;               -> rax = AEGIS_OK
; Purpose : Begin closing one connection: transition to CLOSING, enqueue a
;           Close frame (unless hard or ring lacks 4 bytes -> HARD_DROP),
;           leave every room, break any relay pairing and fire on_close.
;           Idempotent on CLOSING / DEAD / FREE sessions.
; Inputs  : rdi = mux_ctx*, rsi = mux_conn*, edx = RFC 6455 code,
;           ecx = 1 for hard drop (no Close frame), 0 for graceful
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16): local close-frame buffer
; ----------------------------------------------------------------------------
mux_close_conn:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14d, edx
    mov r15d, ecx
    xor ebx, ebx                ; ebx = 1 if we performed the transition

    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_FREE
    je .out
    cmp eax, MUX_STATE_DEAD
    je .out
    cmp eax, MUX_STATE_CLOSING
    jae .already

    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    mov edx, r14d
    call mux_session_begin_close
    mov ebx, 1
.already:
    test r15d, r15d
    jnz .hard
    test dword [r13 + mux_conn.flags], MUX_CONN_F_CLOSE_SENT
    jnz .leave
    lea rdi, [r13 + mux_conn.tx_ring]
    call aegis_ring_avail_write
    cmp rax, 4
    jb .hard
    lea rdi, [rbp + 0]
    mov esi, 16
    mov edx, r14d
    xor ecx, ecx
    xor r8d, r8d
    call mux_ws_encode_close
    test rax, rax
    js .hard
    lea rdi, [r13 + mux_conn.tx_ring]
    lea rsi, [rbp + 0]
    mov rdx, rax
    call aegis_ring_write
    or dword [r13 + mux_conn.flags], (MUX_CONN_F_CLOSE_SENT | MUX_CONN_F_WANT_WRITE)
    jmp .leave
.hard:
    or dword [r13 + mux_conn.flags], MUX_CONN_F_HARD_DROP
.leave:
    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    call mux_room_unsubscribe_all
    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    call mux_bridge_unpair
    test ebx, ebx
    jz .out
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .out
    mov rcx, [rax + mux_dispatch_vtable.on_close]
    test rcx, rcx
    jz .out
    mov rdi, r12
    mov rsi, r13
    mov edx, r14d
    call rcx
.out:
    xor eax, eax
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_drive_handshake(rdi=ctx*, rsi=conn*) -> rax = state reached or <0
; Purpose : Advance a connection through TCP_INIT -> TLS_HS -> WS_UPGRADE ->
;           ACTIVE. dispatch.on_tls_step / on_ws_upgrade return 0 (stay),
;           1 (done) or <0 (fatal -> hard close). Missing hooks complete the
;           stage immediately (standalone / in-memory mode).
; Inputs  : rdi = mux_ctx*, rsi = mux_conn*
; Return  : resulting MUX_STATE_* (>0) or negative AEGIS_ERR_*
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_drive_handshake:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
.again:
    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_TCP_INIT
    je .to_tls
    cmp eax, MUX_STATE_TLS_HS
    je .tls
    cmp eax, MUX_STATE_WS_UPGRADE
    je .ws
    jmp .out

.to_tls:
    mov edx, MUX_STATE_TLS_HS
    jmp .go
.tls:
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .tls_done
    mov r10, [rax + mux_dispatch_vtable.on_tls_step]
    test r10, r10
    jz .tls_done
    mov rdi, r12
    mov rsi, r13
    mov rdx, [rax + mux_dispatch_vtable.hook_ctx]
    call r10
    test rax, rax
    js .fatal
    jz .out                     ; 0 = need more input
.tls_done:
    mov edx, MUX_STATE_WS_UPGRADE
    jmp .go
.ws:
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .ws_done
    mov r10, [rax + mux_dispatch_vtable.on_ws_upgrade]
    test r10, r10
    jz .ws_done
    mov rdi, r12
    mov rsi, r13
    mov rdx, [rax + mux_dispatch_vtable.hook_ctx]
    call r10
    test rax, rax
    js .fatal
    jz .out
.ws_done:
    mov edx, MUX_STATE_ACTIVE
.go:
    mov rdi, r12
    mov rsi, [r13 + mux_conn.conn_id]
    call mux_session_transition
    test rax, rax
    js .out
    jmp .again

.fatal:
    mov rdi, r12
    mov rsi, r13
    mov edx, WS_CLOSE_PROTOCOL_ERR
    mov ecx, 1
    call mux_close_conn
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.out:
    mov eax, [r13 + mux_conn.state]
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; Event handlers: (rdi=ctx*, rsi=mux_event*) -> rax = status (ignored by step)
; ----------------------------------------------------------------------------
_ev_accept:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov rsi, [r13 + mux_event.param0]
    xor edx, edx
    mov ecx, [r13 + mux_event.flags]
    and ecx, (MUX_CONN_F_IS_TLS | MUX_CONN_F_REENCRYPT)
    call mux_session_alloc
    test rax, rax
    js .reject
    mov [r13 + mux_event.conn_id], rax
    mov r14, rax
    mov rdi, r12
    mov rsi, rax
    call mux_session_lookup
    test rax, rax
    jz .out
    mov r15, rax
    mov rcx, [r13 + mux_event.param1]
    mov [r15 + mux_conn.user_ctx], rcx
    mov rdi, r12
    mov rsi, r15
    call mux_drive_handshake
    ; A fatal hook error already hard-closed the session: no read interest.
    cmp dword [r15 + mux_conn.state], MUX_STATE_CLOSING
    jae .out
    ; Report the pending read interest for the new socket
    mov rdi, r12
    mov esi, MUX_ACT_WANT_READ
    xor edx, edx
    mov rcx, r14
    mov r8, [r15 + mux_conn.fd]
    xor r9d, r9d
    call _emit
    or dword [r15 + mux_conn.flags], MUX_CONN_F_WANT_READ
.out:
    xor eax, eax
    FN_EPILOGUE 0
.reject:
    ; Pool exhausted: tell the host to close the fresh fd right away.
    mov qword [r13 + mux_event.conn_id], 0
    mov rdi, r12
    mov esi, MUX_ACT_CLOSE_FD
    mov edx, WS_CLOSE_GOING_AWAY
    xor ecx, ecx
    mov r8, [r13 + mux_event.param0]
    xor r9d, r9d
    call _emit
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0

_ev_read_ready:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov rsi, [r13 + mux_event.conn_id]
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r14, rax
    mov eax, [r14 + mux_conn.state]
    cmp eax, MUX_STATE_CLOSING
    jae .out

    mov rdx, [r13 + mux_event.data_len]
    test rdx, rdx
    jz .after_rx
    mov rax, [r14 + mux_conn.rx_ring + aegis_ring.cap]
    sub rax, [r14 + mux_conn.rx_ring + aegis_ring.count]
    cmp rax, rdx
    jb .overflow
    lea rdi, [r14 + mux_conn.rx_ring]
    mov rsi, [r13 + mux_event.data_ptr]
    call aegis_ring_write
    mov rdi, r12
    mov rsi, [r14 + mux_conn.conn_id]
    mov rdx, [r13 + mux_event.data_len]
    call mux_session_touch_rx
.after_rx:
    cmp dword [r14 + mux_conn.state], MUX_STATE_ACTIVE
    jae .want
    mov rdi, r12
    mov rsi, r14
    call mux_drive_handshake
.want:
    mov eax, [r14 + mux_conn.state]
    cmp eax, MUX_STATE_CLOSING
    jae .out
    mov rdi, r12
    mov esi, MUX_ACT_WANT_READ
    xor edx, edx
    mov rcx, [r14 + mux_conn.conn_id]
    mov r8, [r14 + mux_conn.fd]
    xor r9d, r9d
    call _emit
.out:
    xor eax, eax
    FN_EPILOGUE 0
.overflow:
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_CLOSE_MSG_TOO_BIG
    xor ecx, ecx
    call mux_close_conn
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

_ev_write_ready:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov rsi, [r13 + mux_event.conn_id]
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r14, rax
    mov r15, [r14 + mux_conn.tx_ring + aegis_ring.count]
    test r15, r15
    jz .drained

    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .caller_sent
    mov r10, [rax + mux_dispatch_vtable.on_flush_tx]
    test r10, r10
    jz .caller_sent

    ; chunk = min(count, param0 or scratch_cap, scratch_cap)
    mov rbx, [r12 + mux_ctx.scratch_cap]
    mov rax, [r13 + mux_event.param0]
    test rax, rax
    jz .have_chunk
    cmp rax, rbx
    jae .have_chunk
    mov rbx, rax
.have_chunk:
    cmp rbx, r15
    jbe .chunk_ok
    mov rbx, r15
.chunk_ok:
    lea rdi, [r14 + mux_conn.tx_ring]
    mov rsi, [r12 + mux_ctx.scratch_buf]
    mov rdx, rbx
    xor ecx, ecx
    call aegis_ring_peek
    mov rax, [r12 + mux_ctx.dispatch]
    mov r10, [rax + mux_dispatch_vtable.on_flush_tx]
    mov rdi, r12
    mov rsi, r14
    mov rdx, [r12 + mux_ctx.scratch_buf]
    mov rcx, rbx
    call r10
    test rax, rax
    js .io_err
    mov r15, rax
    jmp .consume

.caller_sent:
    mov r15, [r13 + mux_event.data_len]
    cmp r15, [r14 + mux_conn.tx_ring + aegis_ring.count]
    jbe .consume
    mov r15, [r14 + mux_conn.tx_ring + aegis_ring.count]
.consume:
    test r15, r15
    jz .check
    lea rdi, [r14 + mux_conn.tx_ring]
    mov rsi, r15
    call aegis_ring_consume
.check:
    cmp qword [r14 + mux_conn.tx_ring + aegis_ring.count], 0
    jne .out
.drained:
    and dword [r14 + mux_conn.flags], ~MUX_CONN_F_WANT_WRITE
.out:
    xor eax, eax
    FN_EPILOGUE 0
.io_err:
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_CLOSE_INTERNAL_ERR
    mov ecx, 1
    call mux_close_conn
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; _ev_drop: ERR / HUP — hard drop with the close code in edx (callers below)
_ev_drop:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r14d, edx
    mov rsi, [rsi + mux_event.conn_id]
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov rdi, r12
    mov rsi, rax
    mov edx, r14d
    mov ecx, 1
    call mux_close_conn
    xor eax, eax
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

_ev_err:
    mov edx, WS_CLOSE_INTERNAL_ERR
    jmp _ev_drop
_ev_hup:
    mov edx, WS_CLOSE_GOING_AWAY
    jmp _ev_drop

; _ev_rx_frame: authenticated, rate-limited, ACL-checked frame routing
_ev_rx_frame:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov rsi, [r13 + mux_event.conn_id]
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r14, rax                ; conn*
    cmp dword [r14 + mux_conn.state], MUX_STATE_ACTIVE
    jne .bad_state

    mov rdi, r12
    mov rsi, [r14 + mux_conn.conn_id]
    mov rdx, [r13 + mux_event.data_len]
    call mux_session_touch_rx

    ; Per-connection token bucket: 1 frame + payload bytes
    mov rdi, r12
    mov rsi, [r14 + mux_conn.conn_id]
    mov edx, 1
    mov rcx, [r13 + mux_event.data_len]
    call mux_ratelimit_check_conn
    cmp rax, MUX_RL_HARD_DROP
    je .throttle
    cmp rax, MUX_RL_SOFT_WARN
    jne .route
    mov rdi, r12
    mov esi, MUX_ACT_SOFT_WARN
    xor edx, edx
    mov rcx, [r14 + mux_conn.conn_id]
    mov r8, [r14 + mux_conn.fd]
    xor r9d, r9d
    call _emit

.route:
    mov eax, [r13 + mux_event.flags]
    and eax, 0x0F
    cmp eax, WS_OP_PING
    je .ping
    cmp eax, WS_OP_PONG
    je .out
    cmp eax, WS_OP_CLOSE
    je .close
    cmp eax, WS_OP_CONT
    je .data
    cmp eax, WS_OP_TEXT
    je .data
    cmp eax, WS_OP_BINARY
    je .data
    jmp .out

.ping:
    cmp qword [r13 + mux_event.data_len], 125
    ja .proto
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_OP_PONG
    mov rcx, [r13 + mux_event.data_ptr]
    mov r8, [r13 + mux_event.data_len]
    call mux_bp_enqueue_frame
    jmp .out

.close:
    mov edx, WS_CLOSE_NORMAL
    cmp qword [r13 + mux_event.data_len], 2
    jb .do_close
    mov rax, [r13 + mux_event.data_ptr]
    movzx edx, word [rax]
    xchg dl, dh
.do_close:
    mov rdi, r12
    mov rsi, r14
    xor ecx, ecx
    call mux_close_conn
    jmp .out

.proto:
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_CLOSE_PROTOCOL_ERR
    xor ecx, ecx
    call mux_close_conn
    jmp .out

.throttle:
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_CLOSE_POLICY_VIOLATION
    xor ecx, ecx
    call mux_close_conn
    mov rax, AEGIS_ERR_RATELIMIT
    FN_EPILOGUE 16

.data:
    mov rax, [r13 + mux_event.param1]
    test rax, rax
    jz .no_room
    mov rdi, r12
    mov rsi, [rax + aegis_slice.ptr]
    mov rdx, [rax + aegis_slice.len]
    call mux_room_lookup
    test rax, rax
    jz .nf
    mov [rbp + 0], rax          ; room*

    mov rdi, r12
    mov rsi, [r14 + mux_conn.conn_id]
    mov edx, MUX_ACL_PUBLISH
    mov rcx, rax
    call mux_acl_check
    test rax, rax
    jnz .deny

    mov rdi, r12
    mov rsi, [rbp + 0]
    mov edx, 1
    mov rcx, [r13 + mux_event.data_len]
    call mux_ratelimit_check_room
    cmp rax, MUX_RL_HARD_DROP
    je .room_limited

    xor edx, edx
    cmp qword [r13 + mux_event.param0], 0
    je .have_sender
    mov rdx, [r14 + mux_conn.conn_id]
.have_sender:
    mov eax, [r13 + mux_event.flags]
    and eax, 0x0F
    mov ecx, eax                ; CONT is forwarded as sent by the caller
    mov rdi, r12
    mov rsi, [rbp + 0]
    mov r8, [r13 + mux_event.data_ptr]
    mov r9, [r13 + mux_event.data_len]
    call mux_room_broadcast
    jmp .out

.no_room:
    test dword [r14 + mux_conn.flags], MUX_CONN_F_BRIDGED
    jz .hook
    mov rdi, r12
    mov rsi, [r14 + mux_conn.conn_id]
    mov edx, [r13 + mux_event.flags]
    and edx, 0x0F
    mov rcx, [r13 + mux_event.data_ptr]
    mov r8, [r13 + mux_event.data_len]
    call mux_bridge_relay
    jmp .out
.hook:
    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .out
    mov r10, [rax + mux_dispatch_vtable.on_ws_rx_frame]
    test r10, r10
    jz .out
    mov rdi, r12
    mov rsi, r14
    mov rdx, [r13 + mux_event.data_ptr]
    mov rcx, [r13 + mux_event.data_len]
    mov r8d, [r13 + mux_event.flags]
    and r8d, 0x0F
    call r10
    jmp .out

.deny:
    mov rdi, r12
    mov rsi, r14
    mov edx, WS_CLOSE_POLICY_VIOLATION
    xor ecx, ecx
    call mux_close_conn
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 16
.room_limited:
    mov rax, AEGIS_ERR_RATELIMIT
    FN_EPILOGUE 16
.out:
    xor eax, eax
    FN_EPILOGUE 16
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_check_timeouts(rdi=ctx*) -> rax = connections evicted (>=0) or <0
; Purpose : Enforce lifetimes against the injected clock:
;             * pre-ACTIVE sessions past their handshake deadline -> hard drop
;             * ACTIVE token past auth_exp_ns -> Close 1008
;             * ACTIVE idle for idle_timeout_ns -> keepalive PING
;             * PING outstanding for pong_timeout_ns -> Close 1001 (evict)
;           CLOSING sessions are reaped by mux_collect_actions.
; Inputs  : rdi = mux_ctx*
; Return  : number of connections closed by a timeout rule
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16): [0] = evicted count
; ----------------------------------------------------------------------------
mux_check_timeouts:
    FN_PROLOGUE 16
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    mov r12, rdi
    mov qword [rbp + 0], 0
    call mux_now_ns
    mov r15, rax                ; now
    xor ebx, ebx
.loop:
    cmp ebx, [r12 + mux_ctx.max_conns]
    jae .done
    CONN_PTR r13, rbx
    inc ebx
    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_TCP_INIT
    jb .loop
    cmp eax, MUX_STATE_ACTIVE
    ja .loop
    cmp eax, MUX_STATE_ACTIVE
    je .active

    ; handshake stages
    cmp r15, [r13 + mux_conn.deadline_ns]
    jb .loop
    mov rdi, r12
    mov rsi, r13
    mov edx, WS_CLOSE_POLICY_VIOLATION
    mov ecx, 1
    call mux_close_conn
    jmp .evicted

.active:
    test dword [r13 + mux_conn.flags], MUX_CONN_F_AUTHENTICATED
    jz .keepalive
    mov rax, [r13 + mux_conn.auth_exp_ns]
    test rax, rax
    jz .keepalive
    cmp r15, rax
    jb .keepalive
    mov rdi, r12
    mov rsi, r13
    mov edx, WS_CLOSE_POLICY_VIOLATION
    xor ecx, ecx
    call mux_close_conn
    inc qword [r12 + mux_ctx.stats + mux_stats.auth_failures]
    jmp .evicted

.keepalive:
    test dword [r13 + mux_conn.flags], MUX_CONN_F_PING_SENT
    jnz .await_pong
    mov rax, r15
    sub rax, [r13 + mux_conn.last_rx_ns]
    jb .loop                    ; clock stepped backwards: ignore
    cmp rax, [r12 + mux_ctx.idle_timeout_ns]
    jb .loop
    mov rdi, r12
    mov rsi, r13
    mov edx, WS_OP_PING
    xor ecx, ecx
    xor r8d, r8d
    call mux_bp_enqueue_frame
    test rax, rax
    js .loop                    ; slow client was isolated by the BP path
    or dword [r13 + mux_conn.flags], MUX_CONN_F_PING_SENT
    mov [r13 + mux_conn.ping_sent_ns], r15
    jmp .loop

.await_pong:
    mov rax, r15
    sub rax, [r13 + mux_conn.ping_sent_ns]
    jb .loop
    cmp rax, [r12 + mux_ctx.pong_timeout_ns]
    jb .loop
    mov rdi, r12
    mov rsi, r13
    mov edx, WS_CLOSE_GOING_AWAY
    xor ecx, ecx
    call mux_close_conn

.evicted:
    inc qword [r12 + mux_ctx.stats + mux_stats.timeout_evicts]
    inc qword [rbp + 0]
    jmp .loop

.done:
    mov rax, [rbp + 0]
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_collect_actions(rdi=ctx*) -> rax = actions emitted so far or <0
; Purpose : Scan the session pool and emit socket descriptors:
;             * live session with queued TX bytes           -> WANT_WRITE
;             * CLOSING session that is HARD_DROP, drained
;               after its Close frame, or past grace         -> CLOSE_FD, then
;               the slot is moved to DEAD and freed (generation bump)
; Inputs  : rdi = mux_ctx* (emit buffer installed by mux_step)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_collect_actions:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    mov r12, rdi
    call mux_now_ns
    mov r15, rax
    xor ebx, ebx
.loop:
    cmp ebx, [r12 + mux_ctx.max_conns]
    jae .done
    CONN_PTR r13, rbx
    inc ebx
    mov eax, [r13 + mux_conn.state]
    cmp eax, MUX_STATE_FREE
    je .loop
    cmp eax, MUX_STATE_CLOSING
    je .closing
    cmp eax, MUX_STATE_DEAD
    je .reap

    mov r9, [r13 + mux_conn.tx_ring + aegis_ring.count]
    test r9, r9
    jz .loop
    mov rdi, r12
    mov esi, MUX_ACT_WANT_WRITE
    xor edx, edx
    mov rcx, [r13 + mux_conn.conn_id]
    mov r8, [r13 + mux_conn.fd]
    call _emit
    jmp .loop

.closing:
    test dword [r13 + mux_conn.flags], MUX_CONN_F_HARD_DROP
    jnz .reap
    cmp r15, [r13 + mux_conn.deadline_ns]
    jae .reap
    cmp qword [r13 + mux_conn.tx_ring + aegis_ring.count], 0
    jne .closing_write
    test dword [r13 + mux_conn.flags], MUX_CONN_F_CLOSE_SENT
    jnz .reap
    jmp .loop
.closing_write:
    mov r9, [r13 + mux_conn.tx_ring + aegis_ring.count]
    mov rdi, r12
    mov esi, MUX_ACT_WANT_WRITE
    xor edx, edx
    mov rcx, [r13 + mux_conn.conn_id]
    mov r8, [r13 + mux_conn.fd]
    call _emit
    jmp .loop

.reap:
    mov r14, [r13 + mux_conn.conn_id]
    movzx edx, word [r13 + mux_conn.close_code]
    mov r8, [r13 + mux_conn.fd]
    xor r9d, r9d
    mov rdi, r12
    mov esi, MUX_ACT_CLOSE_FD
    mov rcx, r14
    call _emit
    cmp dword [r13 + mux_conn.state], MUX_STATE_DEAD
    je .free
    mov rdi, r12
    mov rsi, r14
    mov edx, MUX_STATE_DEAD
    call mux_session_transition
.free:
    mov rdi, r12
    mov rsi, r14
    call mux_session_free
    jmp .loop

.done:
    mov rax, [r12 + MUX_EMIT_N]
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_step(rdi=ctx*, rsi=events*, rdx=count, rcx=actions_out*, r8=actions_cap)
;         -> rax = number of mux_action records written, or negative AEGIS_ERR_*
; Purpose : One deterministic tick: dispatch every event in order, then run
;           mux_collect_actions. A failing event never aborts the batch.
;           Actions beyond actions_cap are dropped (level-triggered kinds are
;           re-emitted on the next step).
; Inputs  : rdi = mux_ctx*, rsi = mux_event[count], rdx = count,
;           rcx = mux_action buffer (may be NULL with cap 0), r8 = capacity
; Return  : action count (>= 0) or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_step:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rdx, rdx
    jz .have_events
    test rsi, rsi
    jz .inval
.have_events:
    test rcx, rcx
    jnz .have_out
    xor r8d, r8d
.have_out:
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov [r12 + MUX_EMIT_PTR], rcx
    mov [r12 + MUX_EMIT_CAP], r8
    mov qword [r12 + MUX_EMIT_N], 0

.next:
    test r14, r14
    jz .collect
    mov eax, [r13 + mux_event.kind]
    mov rdi, r12
    mov rsi, r13
    cmp eax, MUX_EV_ACCEPT
    je .h_accept
    cmp eax, MUX_EV_READ_READY
    je .h_read
    cmp eax, MUX_EV_WRITE_READY
    je .h_write
    cmp eax, MUX_EV_RX_FRAME
    je .h_rx
    cmp eax, MUX_EV_ERR
    je .h_err
    cmp eax, MUX_EV_HUP
    je .h_hup
    cmp eax, MUX_EV_TICK
    je .h_tick
    jmp .advance
.h_accept:
    call _ev_accept
    jmp .advance
.h_read:
    call _ev_read_ready
    jmp .advance
.h_write:
    call _ev_write_ready
    jmp .advance
.h_rx:
    call _ev_rx_frame
    jmp .advance
.h_err:
    call _ev_err
    jmp .advance
.h_hup:
    call _ev_hup
    jmp .advance
.h_tick:
    call mux_check_timeouts
.advance:
    add r13, MUX_EVENT_SIZE
    dec r14
    jmp .next

.collect:
    mov rdi, r12
    call mux_collect_actions
    mov rbx, [r12 + MUX_EMIT_N]
    mov qword [r12 + MUX_EMIT_PTR], 0
    mov qword [r12 + MUX_EMIT_CAP], 0
    mov rax, rbx
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
