; ============================================================================
; src/server_mux/info.asm — Module metadata & mux_ctx lifecycle
; ============================================================================
; Module: server_mux (Worker w10)
; Purpose:
;   WebSocket Multi-Room Pub/Sub Router, Generation-Tagged Session Registry,
;   64-bit Monotonic Token-Bucket Rate Limiter, Isolated Slow-Client
;   Backpressure Eviction, HMAC-SHA256 Auth/ACL Validator, and Deterministic
;   Event-Loop Tick Dispatcher.
;
; File Map:
;   server_mux.inc     - Struct definitions & constants
;   info.asm           - Component metadata, mux_ctx init & configuration
;   session_table.asm  - Arena-backed session pool, ABA-safe IDs, lifecycle FSM
;   room_router.asm    - FNV-1a room hash table, sub/unsub, broadcast, bridge
;   ratelimit.asm      - 64-bit clock_ns dual token bucket (frames/s & bytes/s)
;   backpressure.asm   - RFC 6455 framing, high-water checks, slow-client eviction
;   auth_acl.asm       - Bearer/query token parsing, HMAC-SHA256, expiry & ACLs
;   mux_loop.asm       - Deterministic mux_step dispatcher & keepalive timeouts
;
; Public Symbols Exported:
;   info.asm:
;     server_mux_component_info, mux_ctx_init, mux_ctx_set_dispatch,
;     mux_ctx_set_auth_key, mux_ctx_set_timeouts,
;     mux_ctx_set_ratelimit_defaults, mux_ctx_set_ring_params,
;     mux_ctx_get_stats, mux_now_ns, mux_validate_ctx
;   session_table.asm:
;     mux_session_alloc, mux_session_lookup, mux_session_lookup_by_fd,
;     mux_session_transition, mux_session_begin_close, mux_session_free,
;     mux_session_attach_rings, mux_session_set_contexts,
;     mux_session_touch_rx, mux_session_touch_tx
;   room_router.asm:
;     mux_fnv1a_hash, mux_room_create, mux_room_get_or_create,
;     mux_room_lookup, mux_room_delete, mux_room_subscribe,
;     mux_room_unsubscribe, mux_room_unsubscribe_all, mux_room_unicast,
;     mux_room_broadcast, mux_bridge_pair, mux_bridge_unpair,
;     mux_bridge_relay
;   ratelimit.asm:
;     mux_bucket_init, mux_bucket_set_soft_pct, mux_bucket_refill,
;     mux_bucket_consume, mux_ratelimit_check_conn, mux_ratelimit_check_room
;   backpressure.asm:
;     mux_ws_encode_frame, mux_ws_encode_close, mux_bp_check_ring,
;     mux_bp_evict_slow, mux_bp_enqueue_raw, mux_bp_enqueue_frame
;   auth_acl.asm:
;     mux_auth_extract_token, mux_auth_verify, mux_auth_authorize_conn,
;     mux_acl_check
;   mux_loop.asm:
;     mux_step, mux_check_timeouts
;
; ABI Contract:
;   All exported functions follow canonical System V AMD64 convention:
;     Inputs : rdi, rsi, rdx, rcx, r8, r9
;     Return : rax (AEGIS_OK >= 0 on success, negative AEGIS_ERR_* on error)
;     Saved  : rbx, rbp, r12, r13, r14, r15 (plus xmm6..xmm15 untouched)
; ============================================================================
default rel

%include "server_mux.inc"

extern aegis_memset
extern aegis_memcpy
extern aegis_arena_alloc

section .rodata
_smux_name:    db "server_mux", 0
_smux_version: db "4.0.0", 0

section .bss
    alignb 16
_smux_info: resb AEGIS_COMPONENT_INFO_SIZE

section .text
global server_mux_component_info
global mux_ctx_init
global mux_ctx_set_dispatch
global mux_ctx_set_auth_key
global mux_ctx_set_timeouts
global mux_ctx_set_ratelimit_defaults
global mux_ctx_set_ring_params
global mux_ctx_get_stats
global mux_now_ns
global mux_validate_ctx

; ----------------------------------------------------------------------------
; server_mux_component_info() -> rax = aegis_component_info*
; Purpose : Return static metadata descriptor for the server_mux module.
; Inputs  : none
; Return  : rax = pointer to static aegis_component_info struct
; Clobbers: rax, rcx
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
server_mux_component_info:
    lea rax, [rel _smux_info]
    cmp qword [rax + aegis_component_info.name_ptr], 0
    jne .ready
    lea rcx, [rel _smux_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _smux_version]
    mov [rax + aegis_component_info.version_ptr], rcx
    mov qword [rax + aegis_component_info.loc_hint], 4200
    mov qword [rax + aegis_component_info.flags], 1     ; standalone core-only compatible
.ready:
    ret

; ----------------------------------------------------------------------------
; mux_validate_ctx(rdi=ctx*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Verify mux_ctx pointer, magic, version, and core pool pointers.
; Inputs  : rdi = mux_ctx*
; Return  : rax = 0 if valid, AEGIS_ERR_INVAL otherwise
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_validate_ctx:
    test rdi, rdi
    jz .bad
    cmp dword [rdi + mux_ctx.magic], MUX_CTX_MAGIC
    jne .bad
    cmp dword [rdi + mux_ctx.version], MUX_VERSION
    jne .bad
    cmp qword [rdi + mux_ctx.conns], 0
    je .bad
    cmp qword [rdi + mux_ctx.rooms], 0
    je .bad
    xor eax, eax
    ret
.bad:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; mux_now_ns(rdi=ctx*) -> rax = u64 monotonic nanoseconds
; Purpose : Invoke injected env_cbs.clock_ns(clock_ctx) deterministically.
;           Returns 0 if env_cbs or clock_ns is NULL.
; Inputs  : rdi = mux_ctx*
; Return  : rax = monotonic timestamp in nanoseconds
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_now_ns:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .zero
    mov rax, [rdi + mux_ctx.env_cbs]
    test rax, rax
    jz .zero
    mov rcx, [rax + aegis_env_cbs.clock_ns]
    test rcx, rcx
    jz .zero
    mov rdi, [rax + aegis_env_cbs.clock_ctx]
    call rcx
    FN_EPILOGUE 0
.zero:
    xor eax, eax
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ctx_init(rdi=ctx*, rsi=arena*, rdx=env_cbs*, rcx=hash_vt*,
;              r8=max_conns, r9=max_rooms) -> rax = AEGIS_OK or <0
; Purpose : Initialize a mux_ctx, allocate session pool, room pool, FNV-1a
;           hash bucket table, ring slab, and 16 KiB scratch buffer from arena.
; Inputs  : rdi = mux_ctx*
;           rsi = aegis_arena*
;           rdx = aegis_env_cbs* (may be NULL; clock returns 0)
;           rcx = aegis_hash_vtable* (may be NULL unless auth used)
;           r8  = max_conns (1..65536)
;           r9  = max_rooms (1..65536)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL / AEGIS_ERR_NOMEM
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ctx_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_inval
    test r8, r8
    jz .err_inval
    test r9, r9
    jz .err_inval
    cmp r8, 65536
    ja .err_inval
    cmp r9, 65536
    ja .err_inval

    mov r12, rdi                ; r12 = ctx
    mov r13, rsi                ; r13 = arena
    mov r14, r8                 ; r14 = max_conns
    mov r15, r9                 ; r15 = max_rooms

    ; Preserve optional pointers in temp regs across memset? Store after memset.
    push rdx                    ; env_cbs (keep stack 16B aligned with second push)
    push rcx                    ; hash_vt

    mov rdi, r12
    xor rsi, rsi
    mov rdx, MUX_CTX_SIZE
    call aegis_memset

    pop rcx
    pop rdx

    mov dword [r12 + mux_ctx.magic], MUX_CTX_MAGIC
    mov dword [r12 + mux_ctx.version], MUX_VERSION
    mov dword [r12 + mux_ctx.max_conns], r14d
    mov dword [r12 + mux_ctx.max_rooms], r15d
    mov dword [r12 + mux_ctx.next_gen], 1
    mov [r12 + mux_ctx.arena_ptr], r13
    mov [r12 + mux_ctx.env_cbs], rdx
    mov [r12 + mux_ctx.hash_vtable], rcx

    ; Default ring geometry and timeouts
    mov qword [r12 + mux_ctx.ring_cap], MUX_DEFAULT_RING_CAP
    mov qword [r12 + mux_ctx.ring_high_water], MUX_DEFAULT_HIGH_WATER
    mov rax, MUX_DEFAULT_HS_TIMEOUT_NS          ; > 2^31: needs a full imm64
    mov [r12 + mux_ctx.hs_timeout_ns], rax
    mov rax, MUX_DEFAULT_IDLE_TIMEOUT_NS
    mov [r12 + mux_ctx.idle_timeout_ns], rax
    mov rax, MUX_DEFAULT_PONG_TIMEOUT_NS
    mov [r12 + mux_ctx.pong_timeout_ns], rax

    ; Default rate limit settings
    mov qword [r12 + mux_ctx.default_frame_cap], MUX_DEFAULT_FRAME_CAP
    mov qword [r12 + mux_ctx.default_frame_rate], MUX_DEFAULT_FRAME_RATE
    mov qword [r12 + mux_ctx.default_byte_cap], MUX_DEFAULT_BYTE_CAP
    mov qword [r12 + mux_ctx.default_byte_rate], MUX_DEFAULT_BYTE_RATE
    mov dword [r12 + mux_ctx.default_soft_pct], MUX_DEFAULT_SOFT_PCT

    ; Allocate conns array: max_conns * MUX_CONN_SIZE
    mov rax, r14
    imul rax, MUX_CONN_SIZE
    mov rdi, r13
    mov rsi, rax
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .err_nomem
    mov [r12 + mux_ctx.conns], rax
    mov rbx, rax                ; rbx = conns base

    ; Zero conns array
    mov rdi, rbx
    xor rsi, rsi
    mov rdx, r14
    imul rdx, MUX_CONN_SIZE
    call aegis_memset

    ; Link free list of conns: 0 -> 1 -> ... -> (max_conns - 1) -> INVALID
    xor ecx, ecx
.init_conn_fl:
    cmp rcx, r14
    jae .conn_fl_done
    mov rax, rcx
    imul rax, MUX_CONN_SIZE
    add rax, rbx
    mov dword [rax + mux_conn.slot_idx], ecx
    mov dword [rax + mux_conn.generation], 1
    mov dword [rax + mux_conn.state], MUX_STATE_FREE
    mov qword [rax + mux_conn.fd], -1
    lea edx, [ecx + 1]
    cmp rdx, r14
    jb .set_next_conn
    mov edx, MUX_INVALID_IDX
.set_next_conn:
    mov dword [rax + mux_conn.next_free_idx], edx
    inc rcx
    jmp .init_conn_fl
.conn_fl_done:
    mov dword [r12 + mux_ctx.free_head], 0

    ; Allocate rooms array: max_rooms * MUX_ROOM_SIZE
    mov rax, r15
    imul rax, MUX_ROOM_SIZE
    mov rdi, r13
    mov rsi, rax
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .err_nomem
    mov [r12 + mux_ctx.rooms], rax
    mov rbx, rax

    mov rdi, rbx
    xor rsi, rsi
    mov rdx, r15
    imul rdx, MUX_ROOM_SIZE
    call aegis_memset

    ; Link free list of rooms
    xor ecx, ecx
.init_room_fl:
    cmp rcx, r15
    jae .room_fl_done
    mov rax, rcx
    imul rax, MUX_ROOM_SIZE
    add rax, rbx
    mov dword [rax + mux_room.room_id], ecx
    mov dword [rax + mux_room.next_chain], MUX_INVALID_IDX
    mov dword [rax + mux_room.sub_cap], MUX_MAX_SUBS_PER_ROOM
    lea edx, [ecx + 1]
    cmp rdx, r15
    jb .set_next_room
    mov edx, MUX_INVALID_IDX
.set_next_room:
    mov dword [rax + mux_room.next_free], edx
    inc rcx
    jmp .init_room_fl
.room_fl_done:
    mov dword [r12 + mux_ctx.room_free_head], 0

    ; Allocate FNV-1a room hash bucket heads: MUX_ROOM_HASH_BUCKETS * 4
    mov rdi, r13
    mov rsi, MUX_ROOM_HASH_BUCKETS * 4
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .err_nomem
    mov [r12 + mux_ctx.room_buckets], rax

    xor ecx, ecx
.init_buckets:
    cmp rcx, MUX_ROOM_HASH_BUCKETS
    jae .buckets_done
    mov dword [rax + rcx * 4], MUX_INVALID_IDX
    inc rcx
    jmp .init_buckets
.buckets_done:

    ; Allocate connection ring buffer slab: max_conns * 2 * MUX_DEFAULT_RING_CAP
    mov rax, r14
    shl rax, 1                  ; 2 rings (rx + tx) per connection
    imul rax, MUX_DEFAULT_RING_CAP
    mov rdi, r13
    mov rsi, rax
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .err_nomem
    mov [r12 + mux_ctx.ring_mem_base], rax

    ; Allocate 16 KiB scratch buffer for frame encoding / re-encryption
    mov rdi, r13
    mov rsi, MUX_SCRATCH_SIZE
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .err_nomem
    mov [r12 + mux_ctx.scratch_buf], rax
    mov qword [r12 + mux_ctx.scratch_cap], MUX_SCRATCH_SIZE

    xor eax, eax
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

.err_nomem:
    mov dword [r12 + mux_ctx.magic], 0
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ctx_set_dispatch(rdi=ctx*, rsi=dispatch_vt*) -> rax = AEGIS_OK or <0
; Purpose : Attach or replace the optional protocol dispatch vtable.
; Inputs  : rdi = mux_ctx*, rsi = mux_dispatch_vtable* (may be NULL)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_ctx_set_dispatch:
    call mux_validate_ctx
    test rax, rax
    jnz .ret
    mov [rdi + mux_ctx.dispatch], rsi
    xor eax, eax
.ret:
    ret

; ----------------------------------------------------------------------------
; mux_ctx_set_auth_key(rdi=ctx*, rsi=key_ptr, rdx=key_len) -> rax = status
; Purpose : Configure the HMAC-SHA256 signing key for Bearer/query auth.
; Inputs  : rdi = mux_ctx*, rsi = key_ptr, rdx = key_len
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_ctx_set_auth_key:
    call mux_validate_ctx
    test rax, rax
    jnz .ret
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov [rdi + mux_ctx.hmac_key_ptr], rsi
    mov [rdi + mux_ctx.hmac_key_len], rdx
    xor eax, eax
.ret:
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; mux_ctx_set_timeouts(rdi=ctx*, rsi=hs_ns, rdx=idle_ns, rcx=pong_ns)
; Purpose : Configure handshake, idle-ping, and pong deadlines (0 keeps old).
; Inputs  : rdi = mux_ctx*, rsi = hs_ns, rdx = idle_ns, rcx = pong_ns
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_ctx_set_timeouts:
    call mux_validate_ctx
    test rax, rax
    jnz .ret
    test rsi, rsi
    jz .skip_hs
    mov [rdi + mux_ctx.hs_timeout_ns], rsi
.skip_hs:
    test rdx, rdx
    jz .skip_idle
    mov [rdi + mux_ctx.idle_timeout_ns], rdx
.skip_idle:
    test rcx, rcx
    jz .skip_pong
    mov [rdi + mux_ctx.pong_timeout_ns], rcx
.skip_pong:
    xor eax, eax
.ret:
    ret

; ----------------------------------------------------------------------------
; mux_ctx_set_ratelimit_defaults(rdi=ctx*, rsi=f_cap, rdx=f_rate,
;                                rcx=b_cap, r8=b_rate, r9=soft_pct)
; Purpose : Set default token-bucket parameters for newly allocated sessions.
; Inputs  : rdi = mux_ctx*, rsi = frame_cap, rdx = frame_rate, rcx = byte_cap,
;           r8 = byte_rate, r9 = soft_pct (0..100)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_ctx_set_ratelimit_defaults:
    call mux_validate_ctx
    test rax, rax
    jnz .ret
    cmp r9, 100
    ja .inval
    mov [rdi + mux_ctx.default_frame_cap], rsi
    mov [rdi + mux_ctx.default_frame_rate], rdx
    mov [rdi + mux_ctx.default_byte_cap], rcx
    mov [rdi + mux_ctx.default_byte_rate], r8
    mov dword [rdi + mux_ctx.default_soft_pct], r9d
    xor eax, eax
.ret:
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; mux_ctx_set_ring_params(rdi=ctx*, rsi=ring_cap_pow2, rdx=high_water)
; Purpose : Configure ring capacity and high-water mark for future sessions.
;           Reallocates the backing slab from arena if larger than existing.
; Inputs  : rdi = mux_ctx*, rsi = ring_cap (power of 2), rdx = high_water
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL / AEGIS_ERR_NOMEM
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ctx_set_ring_params:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .done
    test rsi, rsi
    jz .inval
    ; Power-of-two validation
    lea rax, [rsi - 1]
    test rsi, rax
    jnz .inval
    cmp rdx, rsi
    ja .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    cmp r13, [r12 + mux_ctx.ring_cap]
    jbe .commit

    ; Allocate expanded slab from arena
    mov eax, [r12 + mux_ctx.max_conns]
    shl rax, 1
    imul rax, r13
    mov rdi, [r12 + mux_ctx.arena_ptr]
    mov rsi, rax
    mov rdx, 16
    call aegis_arena_alloc
    test rax, rax
    jz .nomem
    mov [r12 + mux_ctx.ring_mem_base], rax

.commit:
    mov [r12 + mux_ctx.ring_cap], r13
    test r14, r14
    jnz .set_hw
    mov r14, r13
.set_hw:
    mov [r12 + mux_ctx.ring_high_water], r14
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ctx_get_stats(rdi=ctx*, rsi=out_stats*) -> rax = AEGIS_OK or <0
; Purpose : Copy aggregate mux_stats snapshot into caller buffer.
; Inputs  : rdi = mux_ctx*, rsi = mux_stats*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_ctx_get_stats:
    call mux_validate_ctx
    test rax, rax
    jnz .ret
    test rsi, rsi
    jz .inval
    lea rax, [rdi + mux_ctx.stats]
    mov rdi, rsi
    mov rsi, rax
    mov rdx, MUX_STATS_SIZE
    call aegis_memcpy
    xor eax, eax
.ret:
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
