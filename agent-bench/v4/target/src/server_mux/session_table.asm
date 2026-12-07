; ============================================================================
; src/server_mux/session_table.asm — Arena-backed session pool & lifecycle FSM
; ============================================================================
; Implements O(1) generation-tagged conn_id allocation/lookup (preventing ABA
; slot reuse bugs), strict lifecycle FSM validation:
;   TCP_INIT -> TLS_HS -> WS_UPGRADE -> ACTIVE -> CLOSING -> DEAD
; per-session rx/tx aegis_ring attachment, and clean resource teardown.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_now_ns
extern mux_bucket_init
extern mux_bucket_set_soft_pct
extern mux_room_unsubscribe_all
extern aegis_ring_init
extern aegis_memset
extern aegis_zeroize

section .rodata
; Transition bitmask indexed by current MUX_STATE_* (0..6)
_fsm_allowed_mask:
    db 0                                                                                    ; 0: FREE
    db (1<<MUX_STATE_TLS_HS)|(1<<MUX_STATE_WS_UPGRADE)|(1<<MUX_STATE_ACTIVE)|(1<<MUX_STATE_CLOSING)|(1<<MUX_STATE_DEAD) ; 1: TCP_INIT
    db (1<<MUX_STATE_WS_UPGRADE)|(1<<MUX_STATE_CLOSING)|(1<<MUX_STATE_DEAD)                 ; 2: TLS_HS
    db (1<<MUX_STATE_ACTIVE)|(1<<MUX_STATE_CLOSING)|(1<<MUX_STATE_DEAD)                     ; 3: WS_UPGRADE
    db (1<<MUX_STATE_CLOSING)|(1<<MUX_STATE_DEAD)                                           ; 4: ACTIVE
    db (1<<MUX_STATE_DEAD)                                                                  ; 5: CLOSING
    db 0                                                                                    ; 6: DEAD

section .text
global mux_session_alloc
global mux_session_lookup
global mux_session_lookup_by_fd
global mux_session_transition
global mux_session_begin_close
global mux_session_free
global mux_session_attach_rings
global mux_session_set_contexts
global mux_session_touch_rx
global mux_session_touch_tx

; ----------------------------------------------------------------------------
; mux_session_alloc(rdi=ctx*, rsi=fd, rdx=initial_state, rcx=flags)
;                   -> rax = conn_id (>0) or negative AEGIS_ERR_*
; Purpose : Allocate a connection slot from the O(1) free list, bind rings
;           and token bucket, and return a generation-tagged 64-bit conn_id.
; Inputs  : rdi = mux_ctx*
;           rsi = OS fd (or -1 for in-memory)
;           rdx = initial state (0 defaults to MUX_STATE_TCP_INIT; 1..4 allowed)
;           rcx = MUX_CONN_F_* initial flags
; Return  : rax = 64-bit conn_id on success, or negative AEGIS_ERR_*
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_alloc:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .err_inval

    mov r12, rdi                ; r12 = ctx
    mov r13, rsi                ; r13 = fd

    ; Default/validate initial state
    test rdx, rdx
    jnz .check_state
    mov rdx, MUX_STATE_TCP_INIT
.check_state:
    cmp rdx, MUX_STATE_TCP_INIT
    jb .err_inval
    cmp rdx, MUX_STATE_ACTIVE
    ja .err_inval
    mov r14, rdx                ; r14 = initial_state
    mov r15, rcx                ; r15 = initial_flags

    ; Pop slot from O(1) free list
    mov eax, [r12 + mux_ctx.free_head]
    cmp eax, MUX_INVALID_IDX
    je .err_nomem
    cmp eax, [r12 + mux_ctx.max_conns]
    jae .err_nomem

    mov ebx, eax                ; rbx = slot_idx
    imul rax, rbx, MUX_CONN_SIZE
    add rax, [r12 + mux_ctx.conns]
    push rax                    ; save conn* temporarily
    mov eax, [rax + mux_conn.next_free_idx]
    mov [r12 + mux_ctx.free_head], eax
    pop r8                      ; r8 = conn*

    ; Preserve slot generation (must be >= 1)
    mov eax, [r8 + mux_conn.generation]
    test eax, eax
    jnz .gen_ok
    mov eax, 1
.gen_ok:
    push rax                    ; save generation (8B)
    push r8                     ; save conn* (8B) -> stack 16B aligned!

    ; Zero the 512-byte mux_conn slot cleanly
    mov rdi, r8
    xor rsi, rsi
    mov rdx, MUX_CONN_SIZE
    call aegis_memset

    pop r8                      ; r8 = conn*
    pop rax                     ; rax = generation

    ; Encode conn_id = (generation << 32) | slot_idx
    mov dword [r8 + mux_conn.generation], eax
    mov dword [r8 + mux_conn.slot_idx], ebx
    shl rax, 32
    mov edx, ebx
    or rax, rdx
    mov [r8 + mux_conn.conn_id], rax
    mov [r8 + mux_conn.fd], r13
    mov dword [r8 + mux_conn.state], r14d
    mov dword [r8 + mux_conn.flags], r15d
    mov dword [r8 + mux_conn.next_free_idx], MUX_INVALID_IDX
    mov dword [r8 + mux_conn.acl_mask], MUX_ACL_ALL

    ; Initialize room_indices[0..15] to MUX_INVALID_IDX
    xor ecx, ecx
.init_rooms:
    cmp ecx, MUX_MAX_ROOMS_PER_CONN
    jae .rooms_done
    mov dword [r8 + mux_conn.room_indices + rcx * 4], MUX_INVALID_IDX
    inc ecx
    jmp .init_rooms
.rooms_done:

    ; Save conn* across calls
    mov r13, r8                 ; r13 = conn*

    ; Bind RX and TX rings from ctx slab if present
    mov rax, [r12 + mux_ctx.ring_mem_base]
    test rax, rax
    jz .skip_rings
    mov rcx, [r12 + mux_ctx.ring_cap]
    test rcx, rcx
    jz .skip_rings

    ; slab offset = slot_idx * 2 * ring_cap
    mov rdx, rbx
    shl rdx, 1
    imul rdx, rcx
    add rax, rdx                ; rax = rx_buf
    lea r15, [rax + rcx]        ; r15 = tx_buf

    lea rdi, [r13 + mux_conn.rx_ring]
    mov rsi, rax
    mov rdx, rcx
    mov rcx, [r12 + mux_ctx.ring_high_water]
    call aegis_ring_init
    test rax, rax
    js .rollback_ring

    lea rdi, [r13 + mux_conn.tx_ring]
    mov rsi, r15
    mov rdx, [r12 + mux_ctx.ring_cap]
    mov rcx, [r12 + mux_ctx.ring_high_water]
    call aegis_ring_init
    test rax, rax
    js .rollback_ring

.skip_rings:
    ; Query current monotonic clock_ns
    mov rdi, r12
    call mux_now_ns
    mov r15, rax                ; r15 = now_ns

    mov [r13 + mux_conn.created_ns], r15
    mov [r13 + mux_conn.last_rx_ns], r15
    mov [r13 + mux_conn.last_tx_ns], r15

    ; Set initial deadline according to state
    cmp r14d, MUX_STATE_ACTIVE
    je .active_deadline
    mov rax, [r12 + mux_ctx.hs_timeout_ns]
    add rax, r15
    mov [r13 + mux_conn.deadline_ns], rax
    jmp .init_bucket
.active_deadline:
    mov rax, [r12 + mux_ctx.idle_timeout_ns]
    add rax, r15
    mov [r13 + mux_conn.deadline_ns], rax

.init_bucket:
    lea rdi, [r13 + mux_conn.bucket]
    mov rsi, [r12 + mux_ctx.default_frame_cap]
    mov rdx, [r12 + mux_ctx.default_frame_rate]
    mov rcx, [r12 + mux_ctx.default_byte_cap]
    mov r8,  [r12 + mux_ctx.default_byte_rate]
    mov r9,  r15
    call mux_bucket_init

    lea rdi, [r13 + mux_conn.bucket]
    mov esi, [r12 + mux_ctx.default_soft_pct]
    call mux_bucket_set_soft_pct

    ; Update global stats
    inc qword [r12 + mux_ctx.stats + mux_stats.active_conns]
    inc qword [r12 + mux_ctx.stats + mux_stats.total_accepts]

    mov rax, [r13 + mux_conn.conn_id]
    FN_EPILOGUE 0

.rollback_ring:
    ; Push slot back onto free_head on ring init failure
    mov dword [r13 + mux_conn.state], MUX_STATE_FREE
    mov qword [r13 + mux_conn.conn_id], 0
    mov eax, [r12 + mux_ctx.free_head]
    mov dword [r13 + mux_conn.next_free_idx], eax
    mov dword [r12 + mux_ctx.free_head], ebx
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

.err_nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_lookup(rdi=ctx*, rsi=conn_id) -> rax = mux_conn* or 0
; Purpose : O(1) slot lookup with generation tag verification to prevent
;           ABA reuse of stale connection handles.
; Inputs  : rdi = mux_ctx*, rsi = 64-bit conn_id
; Return  : rax = mux_conn* if active and generation matches, else 0
; Clobbers: rax, rcx, rdx
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_session_lookup:
    test rdi, rdi
    jz .not_found
    cmp dword [rdi + mux_ctx.magic], MUX_CTX_MAGIC
    jne .not_found
    test rsi, rsi
    jz .not_found

    mov edx, esi                ; edx = slot_idx (low 32 bits)
    cmp edx, [rdi + mux_ctx.max_conns]
    jae .not_found

    mov rax, rdx
    imul rax, MUX_CONN_SIZE
    add rax, [rdi + mux_ctx.conns]

    cmp dword [rax + mux_conn.state], MUX_STATE_FREE
    je .not_found

    mov rcx, rsi
    shr rcx, 32                 ; ecx = expected generation
    test ecx, ecx
    jz .not_found
    cmp ecx, [rax + mux_conn.generation]
    jne .not_found
    cmp [rax + mux_conn.conn_id], rsi
    jne .not_found
    ret

.not_found:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; mux_session_lookup_by_fd(rdi=ctx*, rsi=fd) -> rax = mux_conn* or 0
; Purpose : Scan active connection slots for a matching OS socket fd.
; Inputs  : rdi = mux_ctx*, rsi = fd (>= 0)
; Return  : rax = mux_conn* or 0
; Clobbers: rax, rcx, rdx, r8
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_session_lookup_by_fd:
    test rdi, rdi
    jz .not_found
    cmp dword [rdi + mux_ctx.magic], MUX_CTX_MAGIC
    jne .not_found
    test rsi, rsi
    js .not_found

    mov rcx, [rdi + mux_ctx.conns]
    test rcx, rcx
    jz .not_found
    mov edx, [rdi + mux_ctx.max_conns]
    xor r8d, r8d
.scan:
    cmp r8d, edx
    jae .not_found
    cmp dword [rcx + mux_conn.state], MUX_STATE_FREE
    je .next
    cmp [rcx + mux_conn.fd], rsi
    je .found
.next:
    add rcx, MUX_CONN_SIZE
    inc r8d
    jmp .scan
.found:
    mov rax, rcx
    ret
.not_found:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; mux_session_transition(rdi=ctx*, rsi=conn_id, rdx=new_state) -> status
; Purpose : Validate and apply an FSM state transition on a live session.
;           Updates state-dependent deadlines (handshake / idle / close grace).
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = target MUX_STATE_*
; Return  : rax = AEGIS_OK, AEGIS_ERR_NOT_FOUND, or AEGIS_ERR_BAD_STATE
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_transition:
    FN_PROLOGUE 0
    cmp rdx, MUX_STATE_TCP_INIT
    jb .err_inval
    cmp rdx, MUX_STATE_DEAD
    ja .err_inval

    mov r12, rdi                ; r12 = ctx
    mov r13, rdx                ; r13 = new_state

    call mux_session_lookup
    test rax, rax
    jz .err_not_found
    mov r14, rax                ; r14 = conn*

    mov eax, [r14 + mux_conn.state]
    cmp eax, MUX_STATE_DEAD
    ja .err_bad_state

    ; Look up allowed transition mask for current state
    lea r8, [rel _fsm_allowed_mask]
    movzx r9d, byte [r8 + rax]
    mov ecx, r13d
    bt r9d, ecx
    jnc .err_bad_state

    mov dword [r14 + mux_conn.state], r13d

    ; Refresh deadline based on new state
    mov rdi, r12
    call mux_now_ns
    cmp r13d, MUX_STATE_ACTIVE
    je .set_active_dl
    cmp r13d, MUX_STATE_CLOSING
    je .set_close_dl
    cmp r13d, MUX_STATE_DEAD
    je .done_ok
    ; TLS_HS / WS_UPGRADE -> handshake deadline
    add rax, [r12 + mux_ctx.hs_timeout_ns]
    mov [r14 + mux_conn.deadline_ns], rax
    jmp .done_ok

.set_active_dl:
    mov [r14 + mux_conn.last_rx_ns], rax
    add rax, [r12 + mux_ctx.idle_timeout_ns]
    mov [r14 + mux_conn.deadline_ns], rax
    jmp .done_ok

.set_close_dl:
    mov rcx, MUX_DEFAULT_CLOSE_GRACE_NS         ; 5e9 does not fit imm32
    add rax, rcx
    mov [r14 + mux_conn.deadline_ns], rax

.done_ok:
    xor eax, eax
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.err_not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
.err_bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_begin_close(rdi=ctx*, rsi=conn_id, rdx=close_code) -> status
; Purpose : Transition a session to MUX_STATE_CLOSING with a close code.
;           Idempotent if already CLOSING; fails if FREE or DEAD.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = RFC 6455 close code
; Return  : rax = AEGIS_OK or negative AEGIS_ERR_*
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_begin_close:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r15, rax

    mov eax, [r15 + mux_conn.state]
    cmp eax, MUX_STATE_DEAD
    je .bad_state
    cmp eax, MUX_STATE_CLOSING
    je .already_closing

    mov rdi, r12
    mov rsi, r13
    mov rdx, MUX_STATE_CLOSING
    call mux_session_transition
    test rax, rax
    js .ret

.already_closing:
    test r14w, r14w
    jnz .store_code
    mov r14d, WS_CLOSE_NORMAL
.store_code:
    cmp word [r15 + mux_conn.close_code], 0
    jne .ok
    mov word [r15 + mux_conn.close_code], r14w
.ok:
    xor eax, eax
.ret:
    FN_EPILOGUE 0
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_free(rdi=ctx*, rsi=conn_id) -> rax = AEGIS_OK or <0
; Purpose : Unsubscribe session from all rooms, clear any bridge peer link,
;           zeroize auth subject, bump generation (preventing ABA reuse), and
;           return slot to the O(1) free list.
; Inputs  : rdi = mux_ctx*, rsi = conn_id
; Return  : rax = AEGIS_OK or AEGIS_ERR_NOT_FOUND
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_free:
    FN_PROLOGUE 0
    mov r12, rdi                ; r12 = ctx
    mov r13, rsi                ; r13 = conn_id

    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r14, rax                ; r14 = conn*

    ; Unsubscribe from all joined rooms cleanly
    mov rdi, r12
    mov rsi, r13
    call mux_room_unsubscribe_all

    ; Unpair bridge peer if paired
    mov rsi, [r14 + mux_conn.bridge_conn_id]
    test rsi, rsi
    jz .no_bridge
    mov rdi, r12
    call mux_session_lookup
    test rax, rax
    jz .clear_self_bridge
    mov qword [rax + mux_conn.bridge_conn_id], 0
    and dword [rax + mux_conn.flags], ~MUX_CONN_F_BRIDGED
.clear_self_bridge:
    mov qword [r14 + mux_conn.bridge_conn_id], 0
.no_bridge:

    ; Zeroize sensitive auth subject before releasing slot
    lea rdi, [r14 + mux_conn.auth_subject]
    mov rsi, MUX_MAX_SUBJECT_LEN
    call aegis_zeroize

    ; Increment generation (never 0) to invalidate all stale conn_id handles
    mov eax, [r14 + mux_conn.generation]
    inc eax
    test eax, eax
    jnz .gen_nonzero
    mov eax, 1
.gen_nonzero:
    mov dword [r14 + mux_conn.generation], eax
    mov qword [r14 + mux_conn.conn_id], 0
    mov dword [r14 + mux_conn.state], MUX_STATE_FREE
    mov dword [r14 + mux_conn.flags], 0
    mov qword [r14 + mux_conn.fd], -1

    ; Push slot back onto free_head
    mov ebx, [r14 + mux_conn.slot_idx]
    mov eax, [r12 + mux_ctx.free_head]
    mov dword [r14 + mux_conn.next_free_idx], eax
    mov dword [r12 + mux_ctx.free_head], ebx

    ; Update counters
    cmp qword [r12 + mux_ctx.stats + mux_stats.active_conns], 0
    je .skip_dec
    dec qword [r12 + mux_ctx.stats + mux_stats.active_conns]
.skip_dec:
    inc qword [r12 + mux_ctx.stats + mux_stats.total_closes]

    xor eax, eax
    FN_EPILOGUE 0

.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_attach_rings(rdi=ctx*, rsi=conn_id, rdx=rx_buf, rcx=rx_cap_hw,
;                          r8=tx_buf, r9=tx_cap_hw) -> status
; Purpose : Replace a session's RX/TX ring buffers with custom-sized buffers.
;           rcx/r9 pack (high_water << 32) | cap_pow2 (if high_water == 0,
;           defaults to cap_pow2).
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = rx_buf, rcx = rx_cap|(rx_hw<<32)
;           r8 = tx_buf, r9 = tx_cap|(tx_hw<<32)
; Return  : rax = AEGIS_OK or <0
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_attach_rings:
    FN_PROLOGUE 0
    mov r12, rdx                ; rx_buf
    mov r13, rcx                ; rx_cap | (rx_hw << 32)
    mov r14, r8                 ; tx_buf
    mov r15, r9                 ; tx_cap | (tx_hw << 32)

    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov rbx, rax                ; rbx = conn*

    test r12, r12
    jz .try_tx
    lea rdi, [rbx + mux_conn.rx_ring]
    mov rsi, r12
    mov edx, r13d               ; cap_pow2
    mov rcx, r13
    shr rcx, 32                 ; high_water
    call aegis_ring_init
    test rax, rax
    js .ret

.try_tx:
    test r14, r14
    jz .ok
    lea rdi, [rbx + mux_conn.tx_ring]
    mov rsi, r14
    mov edx, r15d               ; cap_pow2
    mov rcx, r15
    shr rcx, 32                 ; high_water
    call aegis_ring_init
    test rax, rax
    js .ret

.ok:
    xor eax, eax
.ret:
    FN_EPILOGUE 0
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_set_contexts(rdi=ctx*, rsi=conn_id, rdx=tls_hs_ctx,
;                          rcx=ws_rx_state, r8=reenc_tx_queue, r9=user_ctx)
; Purpose : Attach external protocol state pointers to a session slot.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx/rcx/r8/r9 = context pointers
; Return  : rax = AEGIS_OK or AEGIS_ERR_NOT_FOUND
; Clobbers: rax, rcx, rdx, r8, r9
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_session_set_contexts:
    push rdx
    push rcx
    call mux_session_lookup
    pop rcx
    pop rdx
    test rax, rax
    jz .not_found
    mov [rax + mux_conn.tls_hs_ctx], rdx
    mov [rax + mux_conn.ws_rx_state], rcx
    mov [rax + mux_conn.reenc_tx_queue], r8
    mov [rax + mux_conn.user_ctx], r9
    xor eax, eax
    ret
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    ret

; ----------------------------------------------------------------------------
; mux_session_touch_rx(rdi=ctx*, rsi=conn_id, rdx=bytes) -> status
; Purpose : Update last_rx_ns, clear PING_SENT, refresh idle deadline, and
;           accumulate RX byte/frame stats.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = rx_bytes
; Return  : rax = AEGIS_OK or AEGIS_ERR_NOT_FOUND
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_touch_rx:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rdx
    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r14, rax

    mov rdi, r12
    call mux_now_ns
    mov [r14 + mux_conn.last_rx_ns], rax
    and dword [r14 + mux_conn.flags], ~MUX_CONN_F_PING_SENT

    cmp dword [r14 + mux_conn.state], MUX_STATE_ACTIVE
    jne .stats
    add rax, [r12 + mux_ctx.idle_timeout_ns]
    mov [r14 + mux_conn.deadline_ns], rax

.stats:
    add [r14 + mux_conn.rx_bytes], r13
    inc qword [r14 + mux_conn.rx_frames]
    add [r12 + mux_ctx.stats + mux_stats.rx_bytes], r13
    inc qword [r12 + mux_ctx.stats + mux_stats.rx_frames]
    xor eax, eax
    FN_EPILOGUE 0
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_session_touch_tx(rdi=ctx*, rsi=conn_id, rdx=bytes) -> status
; Purpose : Update last_tx_ns and accumulate TX byte/frame counters.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = tx_bytes
; Return  : rax = AEGIS_OK or AEGIS_ERR_NOT_FOUND
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_session_touch_tx:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rdx
    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r14, rax

    mov rdi, r12
    call mux_now_ns
    mov [r14 + mux_conn.last_tx_ns], rax
    add [r14 + mux_conn.tx_bytes], r13
    inc qword [r14 + mux_conn.tx_frames]
    add [r12 + mux_ctx.stats + mux_stats.tx_bytes], r13
    inc qword [r12 + mux_ctx.stats + mux_stats.tx_frames]
    xor eax, eax
    FN_EPILOGUE 0
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
