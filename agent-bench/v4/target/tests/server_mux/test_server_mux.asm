; ============================================================================
; tests/server_mux/test_server_mux.asm — Pure-NASM Test Suite for server_mux (w10)
; ============================================================================
; Everything runs in memory with an injected clock and a deterministic fake
; HMAC primitive (no link-time dependency on crypto_hash):
;   1. Metadata, ctx init / configuration validation
;   2. Session table: generation-tagged ids (ABA), FSM, free list
;   3. FNV-1a vectors, room pool with collision chains, delete / reuse
;   4. Subscribe / unsubscribe / ACL / capacity limits
;   5. Unicast, healthy-room broadcast with exclude_sender
;   6. RFC 6455 frame + Close encoding, backpressure isolation primitives
;   7. Token bucket (frames + bytes), soft warn, hard drop, remainders
;   8. Bearer / query token extraction, HMAC verify, expiry, ACL scope
;   9. Relay bridge (plain + reencrypt hook)
;  10. mux_step: handshake FSM, frame routing, close, rate limit, keepalive,
;      pong timeout eviction, auth expiry, flush hook, rx overflow
;  11. Callee-saved register preservation (rbx, rbp, r12..r15; xmm6..xmm15)
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"
%include "server_mux.inc"

DEFINE_OS_ENTRY aegis_main

extern aegis_memcpy
extern aegis_arena_init
extern aegis_arena_reset
extern aegis_ring_peek
extern aegis_ring_write
extern aegis_ring_consume

extern server_mux_component_info
extern mux_ctx_init
extern mux_ctx_set_dispatch
extern mux_ctx_set_auth_key
extern mux_ctx_set_timeouts
extern mux_ctx_set_ratelimit_defaults
extern mux_ctx_set_ring_params
extern mux_ctx_get_stats
extern mux_validate_ctx
extern mux_session_alloc
extern mux_session_lookup
extern mux_session_lookup_by_fd
extern mux_session_transition
extern mux_session_begin_close
extern mux_session_free
extern mux_session_set_contexts
extern mux_fnv1a_hash
extern mux_room_create
extern mux_room_get_or_create
extern mux_room_lookup
extern mux_room_delete
extern mux_room_subscribe
extern mux_room_unsubscribe
extern mux_room_unsubscribe_all
extern mux_room_unicast
extern mux_room_broadcast
extern mux_bridge_pair
extern mux_bridge_unpair
extern mux_bridge_relay
extern mux_bucket_init
extern mux_bucket_set_soft_pct
extern mux_bucket_refill
extern mux_bucket_consume
extern mux_ratelimit_check_conn
extern mux_ratelimit_check_room
extern mux_ws_encode_frame
extern mux_ws_encode_close
extern mux_bp_check_ring
extern mux_bp_enqueue_raw
extern mux_bp_enqueue_frame
extern mux_auth_extract_token
extern mux_auth_verify
extern mux_auth_authorize_conn
extern mux_acl_check
extern mux_step
extern mux_check_timeouts

%define ID(k)   qword [rel _ids + (k) * 8]
%define NS_MS   1000000

; SETARG reg, value — label operands (leading '_') load by address, '-' skips
%macro SETARG 2
    %defstr SA_S %2
    %substr SA_C SA_S 1, 1
    %ifidn SA_C, "_"
        lea %1, [rel %2]
    %elifnidn SA_C, "-"
        mov %1, %2
    %endif
%endmacro

; CALLF fn, a1..a6 — load the six SysV argument registers, then call fn
%macro CALLF 2-7
    SETARG rdi, %2
    %if %0 > 2
        SETARG rsi, %3
    %endif
    %if %0 > 3
        SETARG rdx, %4
    %endif
    %if %0 > 4
        SETARG rcx, %5
    %endif
    %if %0 > 5
        SETARG r8, %6
    %endif
    %if %0 > 6
        SETARG r9, %7
    %endif
    call %1
%endmacro

; ASSERTD / ASSERTW — compare a 32-bit / 16-bit memory field
%macro ASSERTD 2
    mov eax, %1
    ASSERT_EQ rax, %2
%endmacro
%macro ASSERTW 2
    movzx eax, word %1
    ASSERT_EQ rax, %2
%endmacro

; Call / assert shorthands (expected value first)
%macro CALLEQ 2-8
    CALLF %{2:-1}
    ASSERT_EQ rax, %1
%endmacro
%macro ACTKEQ 2
    ACTK %1
    ASSERT_EQ rax, %2
%endmacro
%macro ACTCEQ 2
    ACTC %1
    ASSERT_EQ rax, %2
%endmacro
%macro ACTIDEQ 2
    ACTID %1
    ASSERT_EQ rax, %2
%endmacro
%macro ACTFDEQ 2
    ACTFD %1
    ASSERT_EQ rax, %2
%endmacro
%macro ACTARGEQ 2
    ACTARG %1
    ASSERT_EQ rax, %2
%endmacro
%macro TXEQ 2
    TXCOUNT %1
    ASSERT_EQ rax, %2
%endmacro
%macro VERIFYEQ 2
    VERIFY %1
    ASSERT_EQ rax, %2
%endmacro
%macro STEPEQ 2
    STEP %1
    ASSERT_EQ rax, %2
%endmacro

section .rodata
_hexdigits:     db "0123456789abcdef"
_key:           db "k3y-for-aegis-mux"
KEY_LEN        equ 17
_key2:          db "some-other-key!!!"

_s_chat:        db "chat", 0
_s_alpha:       db "alpha", 0
_s_beta:        db "beta", 0
_s_gamma:       db "gamma", 0
_s_delta:       db "delta", 0
_s_eps:         db "eps", 0
_s_big:         db "big", 0
_s_vip:         db "vip", 0
_s_lobby:       db "lobby", 0
_s_other:       db "other", 0
_s_general:     db "general", 0
_s_hello:       db "hello", 0
_s_hi:          db "hi", 0
_s_foobar:      db "foobar", 0
_s_a:           db "a", 0
_s_nope:        db "nope", 0
_e_abcdef:      db "abc.def"
_e_tok123:      db "tok123"
_e_xyz999:      db "xyz999"
_e_qtok:        db "qtok"
_e_first:       db "first"
_e_alice:       db "alice"
_e_bob:         db "bob"

; Exact wire expectations
_x_hello:       db 0x81, 0x05, "hello"
_x_hello_bin:   db 0x82, 0x05, "hello"
_x_pong_hi:     db 0x8A, 0x02, "hi"
_x_ping0:       db 0x89, 0x00
_x_close1000:   db 0x88, 0x02, 0x03, 0xE8
_x_close1001:   db 0x88, 0x02, 0x03, 0xE9
_x_close1008:   db 0x88, 0x02, 0x03, 0xF0
_x_close1009:   db 0x88, 0x02, 0x03, 0xF1
_x_ping_close1001: db 0x89, 0x00, 0x88, 0x02, 0x03, 0xE9
_x_close_bye:   db 0x88, 0x05, 0x03, 0xE8, "bye"
_x_reenc:       db "RE:xyz"
_x_hdr126:      db 0x81, 0x7E, 0x00, 0x7E
_x_hdr64k:      db 0x82, 0x7F, 0, 0, 0, 0, 0, 1, 0, 0
_p_close_1000:  db 0x03, 0xE8

; Auth fixtures
_hdr_ok:        db "Bearer abc.def", 0
_hdr_ci:        db "bEaReR    tok123", 0
_hdr_full:      db "Authorization: Bearer xyz999", 13, 10, "Host: a", 0
_hdr_basic:     db "Basic Zm9v", 0
_hdr_empty:     db "Bearer   ", 0
_hdr_nospace:   db "Bearerabc", 0
_q_mid:         db "a=1&token=qtok&b=2", 0
_q_first:       db "?token=first", 0
_q_none:        db "a=1&tokens=nope", 0
_pl_ok:         db "sub=alice;exp=100;acl=7", 0
_pl_noacl:      db "sub=bob;exp=100", 0
_pl_acl3:       db "sub=bob;exp=100;acl=3", 0
_pl_exp1:       db "sub=x;exp=1;acl=1", 0
_pl_exp2:       db "sub=x;exp=2;acl=1", 0
_pl_noexp:      db "sub=x;acl=1", 0
_pl_longsub:    db "sub=0123456789012345678901234567890123;exp=100", 0
_pl_bigexp:     db "sub=x;exp=99999999999", 0
_pl_room:       db "sub=r;exp=100;acl=31;room=general", 0
_pl_lobby:      db "sub=l;exp=100;acl=31;room=lobby", 0
_pl_junk:       db "zzz;;k;=;exp=100;unknown=5;acl=2", 0
_pl_badnum:     db "sub=x;exp=1a0", 0

section .bss
    alignb 16
_arena:         resb AEGIS_ARENA_SIZE
_ctx:           resb MUX_CTX_SIZE
_env:           resb AEGIS_ENV_CBS_SIZE
_hvt:           resb AEGIS_HASH_VTABLE_SIZE
_dvt:           resb MUX_DISPATCH_VTABLE_SIZE
_clock_now:     resq 1
_ids:           resq 8
_ids2:          resq 80
_events:        resb MUX_EVENT_SIZE * 16
_actions:       resb MUX_ACTION_SIZE * 32
_bucket:        resb MUX_BUCKET_SIZE
_bucket2:       resb MUX_BUCKET_SIZE
_claims:        resb MUX_AUTH_CLAIMS_SIZE
_stats:         resb MUX_STATS_SIZE
_slice:         resb AEGIS_SLICE_SIZE
_tok:           resb 512
_namebuf:       resb 80
_buf:           resb 256
_bigsrc:        resb 70000
_bigout:        resb 70100
_hk_tls_ret:    resq 1
_hk_tls_n:      resq 1
_hk_ws_ret:     resq 1
_hk_ws_n:       resq 1
_hk_close_n:    resq 1
_hk_close_code: resq 1
_hk_reenc_n:    resq 1
_hk_rx_n:       resq 1
_hk_rx_op:      resq 1
_flush_ret:     resq 1
_flush_len:     resq 1
_flush_buf:     resb 64

section .text

; ============================================================================
; Deterministic environment
; ============================================================================
_t_clock:
    mov rax, [rel _clock_now]
    ret

; _fake_hmac(key, klen, data, dlen, out32): keyed FNV-1a folded + mixed to 32 B
_fake_hmac:
    mov rax, 0xCBF29CE484222325
    mov r9, 0x100000001B3
.k:
    test rsi, rsi
    jz .kd
    movzx r10d, byte [rdi]
    xor rax, r10
    imul rax, r9
    inc rdi
    dec rsi
    jmp .k
.kd:
    xor rax, 0x2F
    imul rax, r9
.d:
    test rcx, rcx
    jz .out
    movzx r10d, byte [rdx]
    xor rax, r10
    imul rax, r9
    inc rdx
    dec rcx
    jmp .d
.out:
    mov r10d, 4
    mov r11, 0x9E3779B97F4A7C15
.o:
    imul rax, r9
    add rax, r11
    mov rsi, rax
    shr rsi, 29
    xor rax, rsi
    mov [r8], rax
    add r8, 8
    dec r10d
    jnz .o
    xor eax, eax
    ret

; Dispatch hooks ------------------------------------------------------------
_hk_tls:
    inc qword [rel _hk_tls_n]
    mov rax, [rel _hk_tls_ret]
    ret
_hk_ws:
    inc qword [rel _hk_ws_n]
    mov rax, [rel _hk_ws_ret]
    ret
_hk_close:
    inc qword [rel _hk_close_n]
    mov [rel _hk_close_code], rdx
    ret
_hk_rx:
    inc qword [rel _hk_rx_n]
    mov [rel _hk_rx_op], r8
    xor eax, eax
    ret
_hk_reenc:                      ; (ctx, src, dst, pt, len, out, cap)
    inc qword [rel _hk_reenc_n]
    mov byte [r9], 'R'
    mov byte [r9 + 1], 'E'
    mov byte [r9 + 2], ':'
    lea rdi, [r9 + 3]
    mov rsi, rcx
    mov rdx, r8
    push r8
    call aegis_memcpy
    pop rax
    add rax, 3
    ret
_hk_flush:                      ; (ctx, conn, ptr, len) -> sent
    mov rax, [rel _flush_ret]
    test rax, rax
    js .err
    cmp rcx, rax
    cmovb rax, rcx
    mov [rel _flush_len], rcx
    push rax
    lea rdi, [rel _flush_buf]
    mov rsi, rdx
    mov rdx, rcx
    cmp rdx, 64
    jbe .cp
    mov edx, 64
.cp:
    call aegis_memcpy
    pop rax
    ret
.err:
    mov rax, AEGIS_ERR_IO
    ret

; ============================================================================
; Helpers
; ============================================================================
; t_setup(rdi=max_conns, rsi=max_rooms): fresh arena + ctx with test defaults
t_setup:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    lea rdi, [rel _arena]
    call aegis_arena_reset
    mov qword [rel _clock_now], 1000000000
    lea rax, [rel _t_clock]
    mov [rel _env + aegis_env_cbs.clock_ns], rax
    lea rax, [rel _fake_hmac]
    mov [rel _hvt + aegis_hash_vtable.hmac_sha256], rax
    CALLEQ AEGIS_OK, mux_ctx_init, _ctx, _arena, _env, _hvt, r12, r13
    CALLEQ AEGIS_OK, mux_ctx_set_auth_key, _ctx, _key, KEY_LEN
    CALLF mux_ctx_set_timeouts, _ctx, 4 * NS_MS, 10 * NS_MS, 6 * NS_MS
    CALLEQ AEGIS_OK, mux_ctx_set_ratelimit_defaults, _ctx, 8, 50, 4096, 50, 20
    ; Reset the dispatch table and hook counters
    CALLF t_zero, _dvt, 0, MUX_DISPATCH_VTABLE_SIZE
    CALLF t_zero, _hk_tls_ret, 0, 8 * 11
    mov qword [rel _flush_ret], 1000
    FN_EPILOGUE 0

; t_zero(rdi=ptr, rsi=byte, rdx=len)
t_zero:
.l:
    test rdx, rdx
    jz .d
    mov [rdi], sil
    inc rdi
    dec rdx
    jmp .l
.d:
    ret

%macro SETUP 2
    CALLF t_setup, %1, %2
%endmacro

; t_strlen(rdi=cstr) -> rax
t_strlen:
    xor eax, eax
.l:
    cmp byte [rdi + rax], 0
    je .d
    inc rax
    jmp .l
.d:
    ret

; t_mkact(rdi=k, rsi=fd) -> rax = conn_id (stored in _ids[k])
t_mkact:
    FN_PROLOGUE 0
    mov r12, rdi
    lea rdi, [rel _ctx]
    lea rsi, [r12 + 100]            ; fd = k + 100
    CALLF mux_session_alloc, -, -, MUX_STATE_ACTIVE, 0
    ASSERT_GE rax, 1
    lea rcx, [rel _ids]
    mov [rcx + r12 * 8], rax
    FN_EPILOGUE 0

%macro MKACT 1
    mov edi, %1
    call t_mkact
%endmacro

; LKUP k -> rax = mux_conn*
%macro LKUP 1
    CALLF mux_session_lookup, _ctx, ID(%1)
%endmacro

; t_sub(rdi=id, rsi=name cstr) -> rax = status
t_sub:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov rdi, rsi
    call t_strlen
    CALLF mux_room_subscribe, _ctx, r12, r13, rax
    FN_EPILOGUE 0

; t_room(rdi=name cstr) -> rax = room* or 0
t_room:
    FN_PROLOGUE 0
    mov r12, rdi
    call t_strlen
    CALLF mux_room_lookup, _ctx, r12, rax
    FN_EPILOGUE 0

; t_name(rdi=i) -> "roomNN" in _namebuf, rax = 6
t_name:
    mov dword [rel _namebuf], 0x6D6F6F72
    mov eax, edi
    xor edx, edx
    mov ecx, 10
    div ecx
    add al, '0'
    add dl, '0'
    mov [rel _namebuf + 4], al
    mov [rel _namebuf + 5], dl
    mov eax, 6
    ret

; t_hex(rdi=src, rsi=n, rdx=dst)
t_hex:
    lea r9, [rel _hexdigits]
    xor ecx, ecx
.l:
    cmp rcx, rsi
    jae .d
    movzx eax, byte [rdi + rcx]
    mov r8d, eax
    shr eax, 4
    movzx eax, byte [r9 + rax]
    mov [rdx + rcx * 2], al
    and r8d, 15
    movzx eax, byte [r9 + r8]
    mov [rdx + rcx * 2 + 1], al
    inc rcx
    jmp .l
.d:
    ret

; t_mk_token(rdi=payload cstr, rsi=key, rdx=klen) -> rax = token length in _tok
t_mk_token:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    call t_strlen
    mov r15, rax
    CALLF aegis_memcpy, _tok, r12, r15
    lea rcx, [rel _tok]
    mov byte [rcx + r15], '.'
    mov rdi, r13
    mov rsi, r14
    lea rdx, [rel _tok]
    mov rcx, r15
    lea r8, [rbp + 0]
    call _fake_hmac
    lea rdi, [rbp + 0]
    mov esi, 32
    lea rdx, [rel _tok]
    lea rdx, [rdx + r15 + 1]
    call t_hex
    lea rax, [r15 + 65]
    FN_EPILOGUE 32

; t_verify(rdi=payload cstr, rsi=key, rdx=klen) -> rax = verify status (claims in _claims)
t_verify_with:
    FN_PROLOGUE 0
    call t_mk_token
    CALLF mux_auth_verify, _ctx, _tok, rax, _claims
    FN_EPILOGUE 0

%macro VERIFY 1
    CALLF t_verify_with, %1, _key, KEY_LEN
%endmacro

; t_ev(edi=idx, esi=kind, rdx=conn_id, rcx=ptr, r8=len, r9d=flags)
t_ev:
    imul rax, rdi, MUX_EVENT_SIZE
    lea r10, [rel _events]
    add r10, rax
    mov [r10 + mux_event.kind], esi
    mov [r10 + mux_event.flags], r9d
    mov [r10 + mux_event.conn_id], rdx
    mov [r10 + mux_event.data_ptr], rcx
    mov [r10 + mux_event.data_len], r8
    mov qword [r10 + mux_event.param0], 0
    mov qword [r10 + mux_event.param1], 0
    ret

%macro EV 6
    CALLF t_ev, %1, %2, %3, 0, %5, %6
%endmacro

; EVD idx, kind, conn, dataLabel, len, flags
%macro EVD 6
    CALLF t_ev, %1, %2, %3, %4, %5, %6
%endmacro

%macro EVP0 2
    mov qword [rel _events + (%1) * MUX_EVENT_SIZE + mux_event.param0], %2
%endmacro
%macro EVP1 2
    mov qword [rel _events + (%1) * MUX_EVENT_SIZE + mux_event.param1], %2
%endmacro

; t_slice(rdi=cstr) sets _slice and returns &_slice
t_slice:
    FN_PROLOGUE 0
    mov [rel _slice + aegis_slice.ptr], rdi
    call t_strlen
    mov [rel _slice + aegis_slice.len], rax
    lea rax, [rel _slice]
    FN_EPILOGUE 0

; EVROOM idx, nameLabel : RX_FRAME room slice -> event param1
%macro EVROOM 2
    lea rdi, [rel %2]
    call t_slice
    mov [rel _events + (%1) * MUX_EVENT_SIZE + mux_event.param1], rax
%endmacro

%macro STEP 1
    CALLF mux_step, _ctx, _events, %1, _actions, 32
%endmacro

; ACT* : load field of action i into eax/rax
%macro ACTK 1
    mov eax, [rel _actions + (%1) * MUX_ACTION_SIZE + mux_action.kind]
%endmacro
%macro ACTC 1
    mov eax, [rel _actions + (%1) * MUX_ACTION_SIZE + mux_action.code]
%endmacro
%macro ACTID 1
    mov rax, [rel _actions + (%1) * MUX_ACTION_SIZE + mux_action.conn_id]
%endmacro
%macro ACTFD 1
    mov rax, [rel _actions + (%1) * MUX_ACTION_SIZE + mux_action.fd]
%endmacro
%macro ACTARG 1
    mov rax, [rel _actions + (%1) * MUX_ACTION_SIZE + mux_action.arg]
%endmacro

; TXCOUNT k -> rax = tx_ring.count of ids[k]
%macro TXCOUNT 1
    LKUP %1
    mov rax, [rax + mux_conn.tx_ring + aegis_ring.count]
%endmacro

; CHKRING k, expectedLabel, len : tx_ring contents must equal expected bytes
%macro CHKRING 3
    push r14
    push r15
    LKUP %1
    lea rdi, [rax + mux_conn.tx_ring]
    CALLEQ %3, aegis_ring_peek, -, _buf, %3, 0
    lea r14, [rel _buf]
    lea r15, [rel %2]
    ASSERT_MEM_EQ r14, r15, %3
    pop r15
    pop r14
%endmacro

; DRAIN k : consume every pending TX byte of ids[k] (host flushed everything)
%macro DRAIN 1
    LKUP %1
    lea rdi, [rax + mux_conn.tx_ring]
    mov rsi, [rdi + aegis_ring.count]
    call aegis_ring_consume
%endmacro

; --- Test 1: metadata, init validation, configuration ---
test_info_and_config:
    FN_PROLOGUE 0
    call server_mux_component_info
    ASSERT_NE rax, 0
    mov r12, rax
    ASSERT_NE qword [r12 + aegis_component_info.name_ptr], 0
    ASSERT_NE qword [r12 + aegis_component_info.version_ptr], 0
    ASSERT_GE qword [r12 + aegis_component_info.loc_hint], 1000
    xor edi, edi
    call mux_validate_ctx
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    ; mux_ctx_init argument validation
    CALLEQ AEGIS_OK, aegis_arena_init, _arena, 2 * 1024 * 1024
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_init, _ctx, _arena, 0, 0, 0, 2
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_init, _ctx, _arena, 0, 0, 65537, 2
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_init, _ctx, _arena, 0, 0, 2, 0
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_init, _ctx, 0, 0, 0, 2, 2
    SETUP 4, 4
    lea rdi, [rel _ctx]
    call mux_validate_ctx
    ASSERT_EQ rax, AEGIS_OK
    ASSERTD [rel _ctx + mux_ctx.magic], MUX_CTX_MAGIC
    ASSERTD [rel _ctx + mux_ctx.max_conns], 4
    ASSERTD [rel _ctx + mux_ctx.free_head], 0
    ASSERT_EQ qword [rel _ctx + mux_ctx.scratch_cap], MUX_SCRATCH_SIZE
    ASSERT_EQ qword [rel _ctx + mux_ctx.ring_cap], MUX_DEFAULT_RING_CAP
    ASSERT_EQ qword [rel _ctx + mux_ctx.hs_timeout_ns], 4 * NS_MS
    ASSERT_EQ qword [rel _ctx + mux_ctx.default_frame_rate], 50
    ; Defaults survive a zero "keep" call; new values are applied
    CALLF mux_ctx_set_timeouts, _ctx, 0, 0, 0
    ASSERT_EQ qword [rel _ctx + mux_ctx.idle_timeout_ns], 10 * NS_MS
    CALLF mux_ctx_set_timeouts, _ctx, 1, 2, 3
    ASSERT_EQ qword [rel _ctx + mux_ctx.pong_timeout_ns], 3
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_set_ratelimit_defaults, _ctx, 1, 1, 1, 1, 101
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_set_ring_params, _ctx, 100, 50
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_set_ring_params, _ctx, 64, 128
    CALLEQ AEGIS_OK, mux_ctx_set_ring_params, _ctx, 64, 48
    ASSERT_EQ qword [rel _ctx + mux_ctx.ring_high_water], 48
    CALLEQ AEGIS_ERR_INVAL, mux_ctx_set_auth_key, _ctx, 0, 4
    MKACT 0
    CALLEQ AEGIS_OK, mux_ctx_get_stats, _ctx, _stats
    ASSERT_EQ qword [rel _stats + mux_stats.active_conns], 1
    ASSERT_EQ qword [rel _stats + mux_stats.total_accepts], 1
    FN_EPILOGUE 0

; --- Test 2: generation-tagged ids (ABA), free list, lookup_by_fd ---
test_session_aba:
    FN_PROLOGUE 0
    SETUP 2, 2
    CALLF mux_session_alloc, _ctx, 10, 0, 0
    mov r12, rax
    mov rcx, 0x100000000
    ASSERT_EQ r12, rcx          ; generation 1, slot 0
    CALLF mux_session_alloc, _ctx, 11, 0, 0
    mov r13, rax
    mov rcx, 0x100000001
    ASSERT_EQ r13, rcx
    CALLEQ AEGIS_ERR_NOMEM, mux_session_alloc, _ctx, 12, 0, 0
    CALLF mux_session_lookup, _ctx, r12
    ASSERT_NE rax, 0
    ASSERT_EQ qword [rax + mux_conn.fd], 10
    mov ecx, [rax + mux_conn.state]
    ASSERT_EQ rcx, MUX_STATE_TCP_INIT
    CALLF mux_session_lookup_by_fd, _ctx, 11
    ASSERT_NE rax, 0
    ASSERT_EQ qword [rax + mux_conn.conn_id], r13
    CALLEQ 0, mux_session_lookup_by_fd, _ctx, 99
    CALLEQ AEGIS_OK, mux_session_free, _ctx, r12
    CALLEQ 0, mux_session_lookup, _ctx, r12   ; stale handle rejected
    CALLF mux_session_alloc, _ctx, 13, 0, 0
    mov r14, rax
    mov rcx, 0x200000000
    ASSERT_EQ r14, rcx                ; same slot, generation 2
    CALLEQ 0, mux_session_lookup, _ctx, r12   ; ABA: old id still dead
    CALLF mux_session_lookup, _ctx, r14
    ASSERT_NE rax, 0
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_session_free, _ctx, r12
    ; forged generation on a live slot
    CALLEQ 0, mux_session_lookup, _ctx, 0x500000001
    CALLEQ 0, mux_session_lookup, _ctx, 0
    CALLF mux_ctx_get_stats, _ctx, _stats
    ASSERT_EQ qword [rel _stats + mux_stats.active_conns], 2
    ASSERT_EQ qword [rel _stats + mux_stats.total_accepts], 3
    ASSERT_EQ qword [rel _stats + mux_stats.total_closes], 1
    FN_EPILOGUE 0

; --- Test 3: lifecycle FSM ---
test_fsm:
    FN_PROLOGUE 0
    SETUP 2, 2
    CALLF mux_session_alloc, _ctx, 5, 0, 0
    mov r12, rax
    CALLEQ AEGIS_OK, mux_session_transition, _ctx, r12, MUX_STATE_ACTIVE
    CALLEQ AEGIS_ERR_BAD_STATE, mux_session_transition, _ctx, r12, MUX_STATE_TLS_HS
    CALLEQ AEGIS_ERR_INVAL, mux_session_transition, _ctx, r12, 9
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_session_transition, _ctx, 0x700000000, MUX_STATE_CLOSING
    ; idle deadline = now + idle_timeout once ACTIVE
    CALLF mux_session_lookup, _ctx, r12
    mov r13, rax
    mov rcx, 1000000000 + 10 * NS_MS
    ASSERT_EQ qword [r13 + mux_conn.deadline_ns], rcx
    CALLEQ AEGIS_OK, mux_session_begin_close, _ctx, r12, WS_CLOSE_GOING_AWAY
    ASSERTD [r13 + mux_conn.state], MUX_STATE_CLOSING
    ASSERTW [r13 + mux_conn.close_code], WS_CLOSE_GOING_AWAY
    CALLEQ AEGIS_OK, mux_session_begin_close, _ctx, r12, WS_CLOSE_POLICY_VIOLATION
    ASSERTW [r13 + mux_conn.close_code], WS_CLOSE_GOING_AWAY
    ; close grace deadline
    mov rcx, 1000000000 + MUX_DEFAULT_CLOSE_GRACE_NS
    ASSERT_EQ qword [r13 + mux_conn.deadline_ns], rcx
    CALLEQ AEGIS_OK, mux_session_transition, _ctx, r12, MUX_STATE_DEAD
    CALLEQ AEGIS_ERR_BAD_STATE, mux_session_begin_close, _ctx, r12, WS_CLOSE_NORMAL
    ; External contexts
    CALLEQ AEGIS_OK, mux_session_set_contexts, _ctx, r12, 0x11, 0x22, 0x33, 0x44
    ASSERT_EQ qword [r13 + mux_conn.tls_hs_ctx], 0x11
    ASSERT_EQ qword [r13 + mux_conn.ws_rx_state], 0x22
    ASSERT_EQ qword [r13 + mux_conn.reenc_tx_queue], 0x33
    ASSERT_EQ qword [r13 + mux_conn.user_ctx], 0x44
    FN_EPILOGUE 0

; --- Test 4: FNV-1a vectors + room pool with collision chains ---
test_fnv_and_room_pool:
    FN_PROLOGUE 0
    CALLF mux_fnv1a_hash, 0, 0
    mov rcx, 0xCBF29CE484222325
    ASSERT_EQ rax, rcx
    CALLF mux_fnv1a_hash, _s_a, 1
    mov rcx, 0xAF63DC4C8601EC8C
    ASSERT_EQ rax, rcx
    CALLF mux_fnv1a_hash, _s_foobar, 6
    mov rcx, 0x85944171F73967E8
    ASSERT_EQ rax, rcx
    SETUP 2, 80
    xor ebx, ebx
.create:
    mov edi, ebx
    call t_name
    CALLF mux_room_create, _ctx, _namebuf, 6, 0
    ASSERT_GE rax, 1                  ; pointer, never an error
    inc ebx
    cmp ebx, 70
    jb .create                        ; 70 names in 64 buckets -> chains
    xor ebx, ebx
.find:
    mov edi, ebx
    call t_name
    CALLF mux_room_lookup, _ctx, _namebuf, 6
    ASSERT_NE rax, 0
    mov r12, rax
    mov ecx, [r12 + mux_room.room_id]
    ASSERT_EQ rcx, rbx                ; created in order from the free list
    inc ebx
    cmp ebx, 70
    jb .find
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.active_rooms], 70
    ; Duplicate create, invalid names, get_or_create returns the same room
    mov edi, 5
    call t_name
    CALLEQ AEGIS_ERR_BAD_STATE, mux_room_create, _ctx, _namebuf, 6, 0
    CALLF mux_room_get_or_create, _ctx, _namebuf, 6, 0
    mov r12, rax
    CALLEQ r12, mux_room_lookup, _ctx, _namebuf, 6
    CALLEQ AEGIS_ERR_INVAL, mux_room_create, _ctx, _namebuf, 0, 0
    CALLEQ AEGIS_ERR_INVAL, mux_room_create, _ctx, _bigsrc, MUX_MAX_ROOM_NAME + 1, 0
    CALLEQ 0, mux_room_lookup, _ctx, _bigsrc, MUX_MAX_ROOM_NAME + 1
    ; Delete the even rooms (splices out of the middle of chains)
    xor ebx, ebx
.del:
    mov edi, ebx
    call t_name
    CALLEQ AEGIS_OK, mux_room_delete, _ctx, _namebuf, 6
    add ebx, 2
    cmp ebx, 70
    jb .del
    xor ebx, ebx
.after:
    mov edi, ebx
    call t_name
    CALLF mux_room_lookup, _ctx, _namebuf, 6
    test ebx, 1
    jz .gone
    ASSERT_NE rax, 0
    jmp .nextc
.gone:
    ASSERT_EQ rax, 0
.nextc:
    inc ebx
    cmp ebx, 70
    jb .after
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.active_rooms], 35
    ; Freed slot is reused first (LIFO free list)
    mov edi, 68
    call t_name
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_delete, _ctx, _namebuf, 6
    CALLF mux_room_create, _ctx, _s_beta, 4, 0
    mov ecx, [rax + mux_room.room_id]
    ASSERT_EQ rcx, 68
    ; Pool exhaustion
    SETUP 2, 2
    CALLF mux_room_create, _ctx, _s_alpha, 5, 0
    CALLF mux_room_create, _ctx, _s_beta, 4, 0
    CALLEQ AEGIS_ERR_NOMEM, mux_room_create, _ctx, _s_gamma, 5, 0
    FN_EPILOGUE 0

; --- Test 5: subscribe / unsubscribe / ACL / limits ---
test_subscribe:
    FN_PROLOGUE 0
    SETUP 70, 4
    MKACT 0
    CALLEQ AEGIS_OK, t_sub, ID(0), _s_alpha
    lea rdi, [rel _s_alpha]
    call t_room
    mov r12, rax
    ASSERT_NE r12, 0
    ASSERTD [r12 + mux_room.sub_count], 1
    LKUP 0
    mov r13, rax
    ASSERTD [r13 + mux_conn.room_count], 1
    mov eax, [r13 + mux_conn.room_indices]
    mov ecx, [r12 + mux_room.room_id]
    ASSERT_EQ rax, rcx
    ASSERT_EQ qword [r13 + mux_conn.room_bitmask], 1
    ASSERT_EQ qword [r12 + mux_room.subs], ID(0)
    CALLEQ AEGIS_OK, t_sub, ID(0), _s_alpha
    ASSERTD [r12 + mux_room.sub_count], 1
    CALLF t_sub, ID(0), _s_beta
    CALLF t_sub, ID(0), _s_gamma
    CALLF t_sub, ID(0), _s_delta
    ASSERTD [r13 + mux_conn.room_count], 4
    ASSERT_EQ qword [r13 + mux_conn.room_bitmask], 0xF
    CALLEQ AEGIS_ERR_NOMEM, t_sub, ID(0), _s_eps
    CALLEQ AEGIS_OK, mux_room_unsubscribe, _ctx, ID(0), _s_beta, 4
    ASSERTD [r13 + mux_conn.room_count], 3
    ASSERT_EQ qword [r13 + mux_conn.room_bitmask], 0xD
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_unsubscribe, _ctx, ID(0), _s_beta, 4
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_unsubscribe, _ctx, ID(0), _s_eps, 3
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_subscribe, _ctx, 0xDEAD, _s_alpha, 5
    CALLEQ AEGIS_OK, mux_room_unsubscribe_all, _ctx, ID(0)
    ASSERTD [r13 + mux_conn.room_count], 0
    ASSERT_EQ qword [r13 + mux_conn.room_bitmask], 0
    ASSERTD [r12 + mux_room.sub_count], 0
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_unsubscribe_all, _ctx, 0xDEAD
    ; ACL: SUBSCRIBE permission and room.acl_required (fresh room pool)
    SETUP 70, 4
    MKACT 0
    LKUP 0
    mov r13, rax
    mov dword [r13 + mux_conn.acl_mask], MUX_ACL_READ | MUX_ACL_PUBLISH
    CALLEQ AEGIS_ERR_AUTH, t_sub, ID(0), _s_alpha
    mov dword [r13 + mux_conn.acl_mask], MUX_ACL_READ | MUX_ACL_SUBSCRIBE
    CALLF mux_room_create, _ctx, _s_vip, 3, MUX_ACL_ADMIN_REKEY
    CALLEQ AEGIS_ERR_AUTH, t_sub, ID(0), _s_vip
    mov dword [r13 + mux_conn.acl_mask], MUX_ACL_ALL
    CALLEQ AEGIS_OK, t_sub, ID(0), _s_vip
    ; connection not yet ACTIVE cannot join
    CALLF mux_session_alloc, _ctx, 500, 0, 0
    CALLEQ AEGIS_ERR_BAD_STATE, t_sub, rax, _s_alpha
    ; 16-rooms-per-connection limit
    SETUP 4, 20
    MKACT 0
    xor ebx, ebx
.many:
    mov edi, ebx
    call t_name
    CALLF t_sub_len6, ID(0), _namebuf
    cmp ebx, 16
    jae .over
    ASSERT_EQ rax, AEGIS_OK
    jmp .nxt
.over:
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW
.nxt:
    inc ebx
    cmp ebx, 17
    jb .many
    ; 64-subscribers-per-room limit
    SETUP 70, 2
    xor ebx, ebx
.fill:
    lea rdi, [rel _ctx]
    lea rsi, [rbx + 200]
    CALLF mux_session_alloc, -, -, MUX_STATE_ACTIVE, 0
    lea rcx, [rel _ids2]
    mov [rcx + rbx * 8], rax
    inc ebx
    cmp ebx, 65
    jb .fill
    xor ebx, ebx
.join:
    lea rcx, [rel _ids2]
    mov rdi, [rcx + rbx * 8]
    lea rsi, [rel _s_big]
    call t_sub
    cmp ebx, 64
    jae .full
    ASSERT_EQ rax, AEGIS_OK
    jmp .jn
.full:
    ASSERT_EQ rax, AEGIS_ERR_NOMEM
.jn:
    inc ebx
    cmp ebx, 65
    jb .join
    FN_EPILOGUE 0

; t_sub_len6(rdi=id, rsi=name6)
t_sub_len6:
    FN_PROLOGUE 0
    mov rdx, rsi
    mov rsi, rdi
    CALLF mux_room_subscribe, _ctx, -, -, 6
    FN_EPILOGUE 0

; --- Test 6: unicast + healthy-room broadcast with exclude_sender, ABA safety ---
test_unicast_broadcast:
    FN_PROLOGUE 0
    SETUP 8, 2
    xor ebx, ebx
.mk:
    mov edi, ebx
    call t_mkact
    lea rcx, [rel _ids]
    mov rdi, [rcx + rbx * 8]
    lea rsi, [rel _s_chat]
    call t_sub
    ASSERT_EQ rax, AEGIS_OK
    inc ebx
    cmp ebx, 4
    jb .mk
    lea rdi, [rel _s_chat]
    call t_room
    mov r12, rax
    CALLEQ 3, mux_room_broadcast, _ctx, r12, ID(1), WS_OP_TEXT, _s_hello, 5
    TXEQ 1, 0
    TXEQ 0, 7
    CHKRING 0, _x_hello, 7
    CHKRING 2, _x_hello, 7
    CHKRING 3, _x_hello, 7
    ASSERT_EQ qword [r12 + mux_room.msg_count], 1
    ASSERT_EQ qword [r12 + mux_room.byte_count], 5
    ASSERT_EQ qword [r12 + mux_room.evict_count], 0
    CALLEQ 4, mux_room_broadcast, _ctx, r12, 0, WS_OP_BINARY, _s_hello, 5
    TXEQ 1, 7
    CHKRING 1, _x_hello_bin, 7
    CALLEQ AEGIS_ERR_INVAL, mux_room_broadcast, _ctx, 0, 0, WS_OP_TEXT, _s_hello, 5
    ; Unicast
    DRAIN 2
    CALLEQ 7, mux_room_unicast, _ctx, ID(2), WS_OP_BINARY, _s_hello, 5
    TXEQ 2, 7
    CHKRING 2, _x_hello_bin, 7
    LKUP 2
    mov rcx, [rel _clock_now]
    ASSERT_EQ qword [rax + mux_conn.last_tx_ns], rcx
    ASSERT_EQ qword [rax + mux_conn.tx_frames], 3
    ; ABA: free #3, a new connection reuses its slot but must not see room traffic
    CALLEQ AEGIS_OK, mux_session_free, _ctx, ID(3)
    ASSERTD [r12 + mux_room.sub_count], 3
    mov edi, 4
    call t_mkact
    CALLEQ 3, mux_room_broadcast, _ctx, r12, 0, WS_OP_TEXT, _s_hello, 5
    TXEQ 4, 0
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_room_unicast, _ctx, ID(3), WS_OP_TEXT, _s_hello, 5
    ; A CLOSING member is skipped, not counted, not an error
    CALLF mux_session_begin_close, _ctx, ID(0), WS_CLOSE_NORMAL
    CALLEQ AEGIS_ERR_CLOSED, mux_room_unicast, _ctx, ID(0), WS_OP_TEXT, _s_hello, 5
    CALLEQ 2, mux_room_broadcast, _ctx, r12, 0, WS_OP_TEXT, _s_hello, 5
    FN_EPILOGUE 0

; --- Test 7: RFC 6455 frame / Close encoding ---
test_ws_encode:
    FN_PROLOGUE 0
    CALLEQ 7, mux_ws_encode_frame, _bigout, 70100, WS_OP_TEXT, _s_hello, 5
    lea r14, [rel _bigout]
    lea r15, [rel _x_hello]
    ASSERT_MEM_EQ r14, r15, 7
    CALLEQ 127, mux_ws_encode_frame, _bigout, 70100, WS_OP_BINARY, _bigsrc, 125
    movzx eax, byte [rel _bigout + 1]
    ASSERT_EQ rax, 125
    CALLEQ 130, mux_ws_encode_frame, _bigout, 70100, WS_OP_TEXT, _bigsrc, 126
    lea r14, [rel _bigout]
    lea r15, [rel _x_hdr126]
    ASSERT_MEM_EQ r14, r15, 4
    CALLEQ 65539, mux_ws_encode_frame, _bigout, 70100, WS_OP_BINARY, _bigsrc, 65535
    ASSERTW [rel _bigout + 2], 0xFFFF
    CALLEQ 65546, mux_ws_encode_frame, _bigout, 70100, WS_OP_BINARY, _bigsrc, 65536
    lea r14, [rel _bigout]
    lea r15, [rel _x_hdr64k]
    ASSERT_MEM_EQ r14, r15, 10
    ; capacity and argument checks
    CALLEQ AEGIS_ERR_TOO_LARGE, mux_ws_encode_frame, _bigout, 6, WS_OP_TEXT, _s_hello, 5
    CALLEQ 7, mux_ws_encode_frame, _bigout, 7, WS_OP_TEXT, _s_hello, 5
    CALLEQ AEGIS_ERR_INVAL, mux_ws_encode_frame, 0, 7, WS_OP_TEXT, _s_hello, 5
    CALLEQ AEGIS_ERR_INVAL, mux_ws_encode_frame, _bigout, 16, WS_OP_TEXT, 0, 3
    CALLEQ 2, mux_ws_encode_frame, _bigout, 16, WS_OP_PING, 0, 0
    lea r14, [rel _bigout]
    lea r15, [rel _x_ping0]
    ASSERT_MEM_EQ r14, r15, 2
    ; Close frames
    CALLEQ 4, mux_ws_encode_close, _buf, 256, WS_CLOSE_POLICY_VIOLATION, 0, 0
    lea r14, [rel _buf]
    lea r15, [rel _x_close1008]
    ASSERT_MEM_EQ r14, r15, 4
    CALLEQ 7, mux_ws_encode_close, _buf, 256, WS_CLOSE_NORMAL, _x_close_bye + 4, 3
    lea r14, [rel _buf]
    lea r15, [rel _x_close_bye]
    ASSERT_MEM_EQ r14, r15, 7
    CALLEQ AEGIS_ERR_TOO_LARGE, mux_ws_encode_close, _buf, 256, WS_CLOSE_NORMAL, _bigsrc, 124
    CALLEQ AEGIS_ERR_TOO_LARGE, mux_ws_encode_close, _buf, 3, WS_CLOSE_NORMAL, 0, 0
    CALLEQ AEGIS_ERR_INVAL, mux_ws_encode_close, 0, 16, WS_CLOSE_NORMAL, 0, 0
    FN_EPILOGUE 0

; --- Test 8: backpressure primitives (per-connection isolation, close / hard drop) ---
test_backpressure:
    FN_PROLOGUE 0
    SETUP 4, 2
    CALLEQ AEGIS_OK, mux_ctx_set_ring_params, _ctx, 64, 48
    MKACT 0
    MKACT 1
    MKACT 2
    CALLF t_sub, ID(0), _s_chat
    CALLF t_sub, ID(1), _s_chat
    LKUP 0
    mov r12, rax
    CALLEQ 40, mux_bp_enqueue_raw, _ctx, r12, _bigsrc, 40
    CALLEQ 20, mux_bp_enqueue_raw, _ctx, r12, _bigsrc, 20
    ASSERT_EQ qword [r12 + mux_conn.tx_ring + aegis_ring.count], 60
    CALLEQ AEGIS_ERR_BACKPRESSURE, mux_bp_enqueue_raw, _ctx, r12, _bigsrc, 2
    ASSERTD [r12 + mux_conn.state], MUX_STATE_CLOSING
    ASSERTW [r12 + mux_conn.close_code], WS_CLOSE_POLICY_VIOLATION
    mov eax, [r12 + mux_conn.flags]
    and eax, MUX_CONN_F_CLOSE_SENT | MUX_CONN_F_HARD_DROP
    ASSERT_EQ rax, MUX_CONN_F_CLOSE_SENT
    ASSERT_EQ qword [r12 + mux_conn.tx_ring + aegis_ring.count], 64
    lea rdi, [r12 + mux_conn.tx_ring]
    CALLEQ 4, aegis_ring_peek, -, _buf, 4, 60
    lea r14, [rel _buf]
    lea r15, [rel _x_close1008]
    ASSERT_MEM_EQ r14, r15, 4
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.backpressure_evicts], 1
    lea rdi, [rel _s_chat]
    call t_room
    ASSERTD [rax + mux_room.sub_count], 1                ; slow client left the room
    CALLEQ AEGIS_ERR_CLOSED, mux_bp_enqueue_raw, _ctx, r12, _bigsrc, 1
    ; The healthy neighbour is untouched
    TXEQ 1, 0
    CALLEQ 7, mux_room_unicast, _ctx, ID(1), WS_OP_TEXT, _s_hello, 5
    ; Hard drop: not even 4 bytes of control space left
    LKUP 2
    mov r13, rax
    CALLF mux_bp_enqueue_raw, _ctx, r13, _bigsrc, 40
    CALLF mux_bp_enqueue_raw, _ctx, r13, _bigsrc, 22
    CALLEQ AEGIS_ERR_BACKPRESSURE, mux_bp_enqueue_raw, _ctx, r13, _bigsrc, 1
    mov eax, [r13 + mux_conn.flags]
    and eax, MUX_CONN_F_CLOSE_SENT | MUX_CONN_F_HARD_DROP
    ASSERT_EQ rax, MUX_CONN_F_HARD_DROP
    ASSERT_EQ qword [r13 + mux_conn.tx_ring + aegis_ring.count], 62
    ASSERTD [r13 + mux_conn.state], MUX_STATE_CLOSING
    ; mux_bp_check_ring
    LKUP 1
    lea rdi, [rax + mux_conn.tx_ring]
    mov esi, 10
    call mux_bp_check_ring
    ASSERT_EQ rax, AEGIS_OK
    LKUP 1
    lea rdi, [rax + mux_conn.tx_ring]
    mov esi, 58                     ; 64 - 7 queued = 57 free
    call mux_bp_check_ring
    ASSERT_EQ rax, AEGIS_ERR_BACKPRESSURE
    lea rdi, [r13 + mux_conn.tx_ring]
    mov esi, 1
    call mux_bp_check_ring          ; over high_water
    ASSERT_EQ rax, AEGIS_ERR_BACKPRESSURE
    CALLEQ AEGIS_ERR_INVAL, mux_bp_check_ring, 0, 1
    ; enqueue_frame encodes through the scratch buffer
    DRAIN 1
    LKUP 1
    CALLEQ 7, mux_bp_enqueue_frame, _ctx, rax, WS_OP_TEXT, _s_hello, 5
    CHKRING 1, _x_hello, 7
    FN_EPILOGUE 0

; --- Test 9: dual token bucket (frames/s + bytes/s) ---
%macro BKT_INIT 4                   ; frame_cap, f_rate, byte_cap, b_rate
    CALLEQ AEGIS_OK, mux_bucket_init, _bucket, %1, %2, %3, %4, 1000000000
%endmacro
%macro BKT_USE 3                    ; frames, bytes, now_ns
    CALLF mux_bucket_consume, _bucket, %1, %2, %3
%endmacro

test_token_bucket:
    FN_PROLOGUE 0
    BKT_INIT 10, 100, 1000, 100
    mov eax, [rel _bucket + mux_bucket.flags]
    and eax, MUX_BUCKET_F_INIT
    ASSERT_EQ rax, MUX_BUCKET_F_INIT
    ASSERTD [rel _bucket + mux_bucket.soft_pct], MUX_DEFAULT_SOFT_PCT
    BKT_USE 7, 100, 1000000000
    ASSERT_EQ rax, MUX_RL_OK
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 3
    ASSERT_EQ qword [rel _bucket + mux_bucket.byte_tokens], 900
    BKT_USE 1, 100, 1000000000
    ASSERT_EQ rax, MUX_RL_SOFT_WARN         ; 2 frames left <= 20% of 10
    mov eax, [rel _bucket + mux_bucket.flags]
    and eax, MUX_BUCKET_F_SOFT_WARN
    ASSERT_NE rax, 0
    BKT_USE 2, 0, 1000000000
    ASSERT_EQ rax, MUX_RL_SOFT_WARN
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    BKT_USE 1, 0, 1000000000
    ASSERT_EQ rax, MUX_RL_HARD_DROP         ; nothing deducted on refusal
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    BKT_USE 0, 5000, 1000000000             ; byte axis over the burst
    ASSERT_EQ rax, MUX_RL_HARD_DROP
    ASSERT_EQ qword [rel _bucket + mux_bucket.byte_tokens], 800
    ; 10 ms @ 100/s -> exactly one frame token and one byte token
    BKT_USE 1, 1, 1000000000 + 10 * NS_MS
    ASSERT_EQ rax, MUX_RL_SOFT_WARN
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    ASSERT_EQ qword [rel _bucket + mux_bucket.byte_tokens], 800
    mov rcx, 1000000000 + 10 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.last_ns], rcx
    ; Sub-token remainders accumulate across ticks (no rounding drift)
    BKT_INIT 10, 100, 1000, 100
    BKT_USE 10, 0, 1000000000
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    CALLF mux_bucket_refill, _bucket, 1000000000 + 4 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_rem], 400000000
    CALLF mux_bucket_refill, _bucket, 1000000000 + 8 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_rem], 800000000
    CALLF mux_bucket_refill, _bucket, 1000000000 + 12 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 1
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_rem], 200000000
    ; Clamp at the burst cap, remainder reset
    BKT_INIT 10, 100, 1000, 100
    BKT_USE 1, 0, 1000000000
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 9
    CALLF mux_bucket_refill, _bucket, 1000000000 + 10 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 10
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_rem], 0
    ; A clock that steps backwards is ignored
    CALLEQ AEGIS_OK, mux_bucket_refill, _bucket, 5
    mov rcx, 1000000000 + 10 * NS_MS
    ASSERT_EQ qword [rel _bucket + mux_bucket.last_ns], rcx
    ; soft_pct validation, soft_pct == 0 disables warnings
    CALLEQ AEGIS_ERR_INVAL, mux_bucket_set_soft_pct, _bucket, 101
    BKT_INIT 4, 100, 100, 100
    CALLEQ AEGIS_OK, mux_bucket_set_soft_pct, _bucket, 0
    BKT_USE 4, 0, 1000000000
    ASSERT_EQ rax, MUX_RL_OK
    ASSERT_EQ qword [rel _bucket + mux_bucket.frame_tokens], 0
    ; Uninitialised bucket / NULL
    CALLEQ AEGIS_ERR_INVAL, mux_bucket_refill, _bucket2, 1000000000
    CALLEQ AEGIS_ERR_INVAL, mux_bucket_init, 0, 0, 0, 0, 0, 0
    FN_EPILOGUE 0

; --- Test 10: ctx-level rate limit (per connection and per room) ---
test_ratelimit_ctx:
    FN_PROLOGUE 0
    SETUP 4, 2
    MKACT 0
    xor ebx, ebx
.hits:
    CALLF mux_ratelimit_check_conn, _ctx, ID(0), 1, 10
    cmp ebx, 6
    jb .ok
    cmp ebx, 8
    jb .soft
    ASSERT_EQ rax, MUX_RL_HARD_DROP
    jmp .nx
.soft:
    ASSERT_EQ rax, MUX_RL_SOFT_WARN
    jmp .nx
.ok:
    ASSERT_EQ rax, MUX_RL_OK
.nx:
    inc ebx
    cmp ebx, 9
    jb .hits
    LKUP 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_SOFT_WARNED
    ASSERT_NE rax, 0
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.ratelimit_drops], 1
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_ratelimit_check_conn, _ctx, 0x9900000000, 1, 1
    ; byte burst
    MKACT 1
    CALLEQ MUX_RL_HARD_DROP, mux_ratelimit_check_conn, _ctx, ID(1), 1, 5000
    ; room bucket (4x defaults)
    CALLF mux_room_create, _ctx, _s_alpha, 5, 0
    mov r12, rax
    ASSERT_EQ qword [r12 + mux_room.bucket + mux_bucket.frame_cap], 32
    CALLEQ MUX_RL_OK, mux_ratelimit_check_room, _ctx, r12, 1, 10
    CALLEQ MUX_RL_HARD_DROP, mux_ratelimit_check_room, _ctx, r12, 1000, 0
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.ratelimit_drops], 3
    CALLEQ AEGIS_ERR_INVAL, mux_ratelimit_check_room, _ctx, 0, 1, 1
    FN_EPILOGUE 0

; --- Test 11: Bearer / query token extraction ---
; t_extract(rdi=cstr, rsi=kind) -> rax status; slice in _slice
t_extract:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    call t_strlen
    CALLF mux_auth_extract_token, r12, rax, r13, _slice
    FN_EPILOGUE 0

%macro EXTRACT 4                    ; cstr, kind, expected_label, expected_len
    CALLEQ AEGIS_OK, t_extract, %1, %2
    ASSERT_EQ qword [rel _slice + aegis_slice.len], %4
    mov r14, [rel _slice + aegis_slice.ptr]
    lea r15, [rel %3]
    ASSERT_MEM_EQ r14, r15, %4
%endmacro
%macro EXTRACT_FAIL 2
    CALLEQ AEGIS_ERR_AUTH, t_extract, %1, %2
%endmacro

test_auth_extract:
    FN_PROLOGUE 0
    EXTRACT _hdr_ok, 0, _e_abcdef, 7
    EXTRACT _hdr_ci, 0, _e_tok123, 6
    EXTRACT _hdr_full, 0, _e_xyz999, 6
    EXTRACT_FAIL _hdr_basic, 0
    EXTRACT_FAIL _hdr_empty, 0
    EXTRACT_FAIL _hdr_nospace, 0
    EXTRACT _q_mid, 1, _e_qtok, 4
    EXTRACT _q_first, 1, _e_first, 5
    EXTRACT_FAIL _q_none, 1
    CALLEQ AEGIS_ERR_INVAL, t_extract, _hdr_ok, 5   ; unknown kind
    CALLEQ AEGIS_ERR_INVAL, mux_auth_extract_token, _hdr_ok, 7, 0, 0   ; NULL out slice
    CALLEQ AEGIS_ERR_INVAL, mux_auth_extract_token, 0, 7, 0, _slice
    CALLEQ AEGIS_ERR_AUTH, mux_auth_extract_token, _hdr_ok, 0, 0, _slice
    FN_EPILOGUE 0

; --- Test 12: HMAC token verification, forged / expired / malformed tokens ---
; t_verify_tok(rdi=len) -> rax : verify _tok as-is
t_verify_tok:
    FN_PROLOGUE 0
    mov rdx, rdi
    CALLF mux_auth_verify, _ctx, _tok, -, _claims
    FN_EPILOGUE 0

test_auth_verify:
    FN_PROLOGUE 0
    SETUP 2, 2
    VERIFYEQ _pl_ok, AEGIS_OK
    ASSERTD [rel _claims + mux_auth_claims.acl_mask], 7
    ASSERTD [rel _claims + mux_auth_claims.sub_len], 5
    mov rcx, 100 * 1000000000
    ASSERT_EQ qword [rel _claims + mux_auth_claims.exp_ns], rcx
    ASSERTD [rel _claims + mux_auth_claims.flags], MUX_CLAIM_F_HAS_SUB | MUX_CLAIM_F_HAS_EXP | MUX_CLAIM_F_HAS_ACL
    lea r14, [rel _claims + mux_auth_claims.subject]
    lea r15, [rel _e_alice]
    ASSERT_MEM_EQ r14, r15, 5
    ; Room scope claim
    VERIFYEQ _pl_room, AEGIS_OK
    CALLF mux_fnv1a_hash, _s_general, 7
    ASSERT_EQ qword [rel _claims + mux_auth_claims.room_hash], rax
    mov eax, [rel _claims + mux_auth_claims.flags]
    and eax, MUX_CLAIM_F_HAS_ROOM
    ASSERT_NE rax, 0
    ; Unknown keys and empty segments are skipped
    VERIFYEQ _pl_junk, AEGIS_OK
    ASSERTD [rel _claims + mux_auth_claims.acl_mask], 2
    ; Forged signature (last hex digit flipped)
    VERIFY _pl_ok
    mov r12, rax                    ; status first
    lea rdi, [rel _pl_ok]
    call t_strlen
    lea r13, [rax + 65]             ; token length
    lea r8, [rel _tok]
    cmp byte [r8 + r13 - 1], '0'
    mov al, '0'
    jne .set
    mov al, '1'
.set:
    mov [r8 + r13 - 1], al
    mov rdi, r13
    call t_verify_tok
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.auth_failures], 1
    ; Tampered payload (acl 7 -> 3) under the original signature
    VERIFY _pl_ok
    mov byte [rel _tok + 22], '3'
    mov rdi, r13
    call t_verify_tok
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    ; Signed with a different key
    CALLEQ AEGIS_ERR_AUTH, t_verify_with, _pl_ok, _key2, 16
    ; Malformed shapes: short sig, non-hex digit, no dot, upper-case hex
    VERIFY _pl_ok
    lea rdi, [r13 - 1]
    call t_verify_tok
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    VERIFY _pl_ok
    lea r8, [rel _tok]
    mov byte [r8 + r13 - 3], 'g'
    mov rdi, r13
    call t_verify_tok
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    CALLEQ AEGIS_ERR_AUTH, mux_auth_verify, _ctx, _hdr_ok, 5, _claims
    VERIFY _pl_ok
    lea rcx, [r13 - 64]
    lea r8, [rel _tok]
.upper:
    cmp rcx, r13
    jae .uppered
    mov al, [r8 + rcx]
    cmp al, 'a'
    jb .un
    cmp al, 'f'
    ja .un
    sub al, 32
    mov [r8 + rcx], al
.un:
    inc rcx
    jmp .upper
.uppered:
    mov rdi, r13
    call t_verify_tok
    ASSERT_EQ rax, AEGIS_OK
    ; Claim policy: exp mandatory, bounded subject, sane numbers
    VERIFYEQ _pl_noexp, AEGIS_ERR_AUTH
    VERIFYEQ _pl_longsub, AEGIS_ERR_AUTH
    VERIFYEQ _pl_bigexp, AEGIS_ERR_AUTH
    VERIFYEQ _pl_badnum, AEGIS_ERR_AUTH
    ; Expiry against the injected clock: now >= exp is expired
    VERIFYEQ _pl_exp2, AEGIS_OK   ; exp 2 s, now 1 s
    VERIFYEQ _pl_exp1, AEGIS_ERR_AUTH   ; exp == now
    mov qword [rel _clock_now], 2000000000
    VERIFYEQ _pl_exp2, AEGIS_ERR_AUTH
    mov qword [rel _clock_now], 1999999999
    VERIFYEQ _pl_exp2, AEGIS_OK
    ; Misconfiguration
    mov rax, [rel _ctx + mux_ctx.hmac_key_ptr]
    mov qword [rel _ctx + mux_ctx.hmac_key_ptr], 0
    VERIFYEQ _pl_ok, AEGIS_ERR_INVAL
    lea rax, [rel _key]
    mov [rel _ctx + mux_ctx.hmac_key_ptr], rax
    mov rax, [rel _ctx + mux_ctx.hash_vtable]
    mov qword [rel _ctx + mux_ctx.hash_vtable], 0
    VERIFYEQ _pl_ok, AEGIS_ERR_INVAL
    CALLEQ AEGIS_ERR_INVAL, mux_auth_verify, _ctx, 0, 0, _claims
    FN_EPILOGUE 0

; --- Test 13: authorize_conn + ACL checks ---
%macro AUTHZ 2                      ; id_expr, payload label
    CALLF t_mk_token, %2, _key, KEY_LEN
    CALLF mux_auth_authorize_conn, _ctx, %1, _tok, rax
%endmacro

%macro ACLCHK 3                     ; id_expr, mask, room_reg_or_0
    CALLF mux_acl_check, _ctx, %1, %2, %3
%endmacro

test_authorize_acl:
    FN_PROLOGUE 0
    SETUP 4, 4
    MKACT 0
    MKACT 1
    MKACT 2
    MKACT 3
    AUTHZ ID(0), _pl_acl3
    ASSERT_EQ rax, AEGIS_OK
    LKUP 0
    mov r12, rax
    ASSERTD [r12 + mux_conn.acl_mask], 3
    mov eax, [r12 + mux_conn.flags]
    and eax, MUX_CONN_F_AUTHENTICATED
    ASSERT_NE rax, 0
    ASSERTW [r12 + mux_conn.auth_sub_len], 3
    lea r14, [r12 + mux_conn.auth_subject]
    lea r15, [rel _e_bob]
    ASSERT_MEM_EQ r14, r15, 3
    mov rcx, 100 * 1000000000
    ASSERT_EQ qword [r12 + mux_conn.auth_exp_ns], rcx
    ACLCHK ID(0), MUX_ACL_PUBLISH, 0
    ASSERT_EQ rax, AEGIS_OK
    ACLCHK ID(0), MUX_ACL_READ | MUX_ACL_PUBLISH, 0
    ASSERT_EQ rax, AEGIS_OK
    ACLCHK ID(0), MUX_ACL_ADMIN_REKEY, 0
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    ACLCHK ID(0), MUX_ACL_READ | MUX_ACL_ADMIN_REKEY, 0
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    ; Room-level requirement
    CALLF mux_room_create, _ctx, _s_vip, 3, MUX_ACL_SUBSCRIBE
    mov r13, rax
    ACLCHK ID(0), MUX_ACL_READ, r13
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    CALLF mux_room_create, _ctx, _s_alpha, 5, 0
    ACLCHK ID(0), MUX_ACL_READ, rax
    ASSERT_EQ rax, AEGIS_OK
    ; Expiry mid-session
    mov rax, 100 * 1000000000
    mov [rel _clock_now], rax
    ACLCHK ID(0), MUX_ACL_READ, 0
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    mov qword [rel _clock_now], 1000000000
    ; Default grant when the token has no acl claim
    AUTHZ ID(1), _pl_noacl
    ASSERT_EQ rax, AEGIS_OK
    LKUP 1
    ASSERTD [rax + mux_conn.acl_mask], MUX_ACL_READ | MUX_ACL_SUBSCRIBE
    ; Room-scoped token
    CALLF mux_room_create, _ctx, _s_lobby, 5, 0
    mov r14, rax
    CALLF mux_room_create, _ctx, _s_other, 5, 0
    mov r15, rax
    AUTHZ ID(2), _pl_lobby
    ASSERT_EQ rax, AEGIS_OK
    ACLCHK ID(2), MUX_ACL_READ, r14
    ASSERT_EQ rax, AEGIS_OK
    ACLCHK ID(2), MUX_ACL_READ, r15
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    ; A forged token leaves the connection untouched
    CALLF t_mk_token, _pl_ok, _key2, 16
    CALLEQ AEGIS_ERR_AUTH, mux_auth_authorize_conn, _ctx, ID(3), _tok, rax
    LKUP 3
    mov rdx, rax
    ASSERTD [rdx + mux_conn.acl_mask], MUX_ACL_ALL
    mov eax, [rdx + mux_conn.flags]
    and eax, MUX_CONN_F_AUTHENTICATED
    ASSERT_EQ rax, 0
    AUTHZ 0x7700000001, _pl_ok
    ASSERT_EQ rax, AEGIS_ERR_NOT_FOUND
    ACLCHK 0x7700000001, MUX_ACL_READ, 0
    ASSERT_EQ rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; --- Test 14: relay bridge ---
test_bridge:
    FN_PROLOGUE 0
    SETUP 6, 2
    MKACT 0
    MKACT 1
    MKACT 2
    CALLEQ AEGIS_ERR_INVAL, mux_bridge_pair, _ctx, ID(0), ID(0)
    CALLEQ AEGIS_OK, mux_bridge_pair, _ctx, ID(0), ID(1)
    LKUP 0
    ASSERT_EQ qword [rax + mux_conn.bridge_conn_id], ID(1)
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_BRIDGED
    ASSERT_NE rax, 0
    LKUP 1
    ASSERT_EQ qword [rax + mux_conn.bridge_conn_id], ID(0)
    CALLEQ AEGIS_ERR_BAD_STATE, mux_bridge_pair, _ctx, ID(0), ID(2)
    CALLEQ AEGIS_ERR_NOT_FOUND, mux_bridge_pair, _ctx, ID(2), 0x6600000001
    ; Plain relay -> framed bytes land on the peer only
    CALLEQ 7, mux_bridge_relay, _ctx, ID(0), WS_OP_BINARY, _s_hello, 5
    CHKRING 1, _x_hello_bin, 7
    TXEQ 0, 0
    CALLEQ AEGIS_ERR_BAD_STATE, mux_bridge_relay, _ctx, ID(2), WS_OP_BINARY, _s_hello, 5
    ; Re-encrypt hook produces the outbound bytes
    DRAIN 1
    lea rax, [rel _hk_reenc]
    mov [rel _dvt + mux_dispatch_vtable.on_reencrypt], rax
    CALLF mux_ctx_set_dispatch, _ctx, _dvt
    CALLEQ 6, mux_bridge_relay, _ctx, ID(0), WS_OP_TEXT, _x_reenc + 3, 3
    ASSERT_EQ qword [rel _hk_reenc_n], 1
    CHKRING 1, _x_reenc, 6
    ; Unpair from either side, idempotent
    CALLEQ AEGIS_OK, mux_bridge_unpair, _ctx, ID(1)
    LKUP 0
    ASSERT_EQ qword [rax + mux_conn.bridge_conn_id], 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_BRIDGED
    ASSERT_EQ rax, 0
    CALLEQ AEGIS_OK, mux_bridge_unpair, _ctx, ID(1)
    CALLEQ AEGIS_ERR_BAD_STATE, mux_bridge_relay, _ctx, ID(0), WS_OP_TEXT, _s_hello, 5
    ; ACL BRIDGE required on both ends
    LKUP 2
    and dword [rax + mux_conn.acl_mask], ~MUX_ACL_BRIDGE
    CALLEQ AEGIS_ERR_AUTH, mux_bridge_pair, _ctx, ID(0), ID(2)
    ; Peer teardown clears the survivor's pairing
    CALLEQ AEGIS_OK, mux_bridge_pair, _ctx, ID(0), ID(1)
    CALLF mux_session_free, _ctx, ID(1)
    LKUP 0
    ASSERT_EQ qword [rax + mux_conn.bridge_conn_id], 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_BRIDGED
    ASSERT_EQ rax, 0
    ; Handshaking sessions cannot be bridged
    CALLF mux_session_alloc, _ctx, 77, 0, 0
    CALLEQ AEGIS_ERR_BAD_STATE, mux_bridge_pair, _ctx, ID(0), rax
    FN_EPILOGUE 0

; --- Test 15: mux_step handshake FSM (hooks), pool exhaustion, handshake timeout ---
%macro HOOKS_ON 0
    lea rax, [rel _hk_tls]
    mov [rel _dvt + mux_dispatch_vtable.on_tls_step], rax
    lea rax, [rel _hk_ws]
    mov [rel _dvt + mux_dispatch_vtable.on_ws_upgrade], rax
    lea rax, [rel _hk_close]
    mov [rel _dvt + mux_dispatch_vtable.on_close], rax
    CALLF mux_ctx_set_dispatch, _ctx, _dvt
%endmacro

%macro ACCEPT 3                     ; idx, fd, user_ctx
    EV %1, MUX_EV_ACCEPT, 0, 0, 0, 0
    EVP0 %1, %2
    EVP1 %1, %3
%endmacro

test_step_handshake:
    FN_PROLOGUE 0
    SETUP 4, 2
    HOOKS_ON
    mov qword [rel _hk_tls_ret], 0
    mov qword [rel _hk_ws_ret], 1
    ACCEPT 0, 7, 0x55
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_WANT_READ
    ACTFDEQ 0, 7
    mov r12, [rel _events + mux_event.conn_id]
    ASSERT_NE r12, 0
    ACTIDEQ 0, r12
    CALLF mux_session_lookup, _ctx, r12
    mov r13, rax
    ASSERTD [r13 + mux_conn.state], MUX_STATE_TLS_HS         ; hook asked for more input
    ASSERT_EQ qword [r13 + mux_conn.user_ctx], 0x55
    ASSERT_EQ qword [rel _hk_tls_n], 1
    ASSERT_EQ qword [rel _hk_ws_n], 0
    mov qword [rel _hk_tls_ret], 1
    EVD 0, MUX_EV_READ_READY, r12, _s_hello, 5, 0
    STEPEQ 1, 1
    ASSERTD [r13 + mux_conn.state], MUX_STATE_ACTIVE         ; TLS done -> upgrade done -> ACTIVE
    ASSERT_EQ qword [rel _hk_ws_n], 1
    ASSERT_EQ qword [r13 + mux_conn.rx_ring + aegis_ring.count], 5
    EVD 0, MUX_EV_READ_READY, r12, _s_hello, 5, 0
    STEP 1
    ASSERT_EQ qword [r13 + mux_conn.rx_ring + aegis_ring.count], 10
    ASSERT_EQ qword [r13 + mux_conn.rx_bytes], 10
    ; Fatal hook error: protocol failure, hard close, slot reaped in the same step
    mov qword [rel _hk_tls_ret], AEGIS_ERR_PROTOCOL
    ACCEPT 0, 8, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTFDEQ 0, 8
    ACTCEQ 0, WS_CLOSE_PROTOCOL_ERR
    ASSERT_EQ qword [rel _hk_close_n], 1
    CALLEQ 0, mux_session_lookup, _ctx, [rel _events + mux_event.conn_id]
    ; Handshake timeout (4 ms) closes a stalled TLS_HS connection
    mov qword [rel _hk_tls_ret], 0
    ACCEPT 0, 9, 0
    STEPEQ 1, 1
    add qword [rel _clock_now], 3 * NS_MS
    EV 0, MUX_EV_TICK, 0, 0, 0, 0
    STEPEQ 1, 0   ; still inside the deadline
    add qword [rel _clock_now], 1 * NS_MS
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTFDEQ 0, 9
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.timeout_evicts], 1
    ; Pool exhaustion: the host is told to close the surplus fd
    SETUP 1, 1
    ACCEPT 0, 1, 0
    STEP 1
    ACCEPT 0, 2, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTFDEQ 0, 2
    ACTIDEQ 0, 0
    ; Standalone mode (no hooks): ACCEPT lands directly in ACTIVE
    SETUP 2, 1
    ACCEPT 0, 3, 0
    STEP 1
    CALLF mux_session_lookup, _ctx, [rel _events + mux_event.conn_id]
    ASSERTD [rax + mux_conn.state], MUX_STATE_ACTIVE
    FN_EPILOGUE 0

; --- Test 16: mux_step frame routing (room publish, ping/pong, level-triggered WRITE) ---
test_step_frames:
    FN_PROLOGUE 0
    SETUP 8, 4
    xor ebx, ebx
.mk:
    mov edi, ebx
    call t_mkact
    lea rcx, [rel _ids]
    mov rdi, [rcx + rbx * 8]
    lea rsi, [rel _s_chat]
    call t_sub
    inc ebx
    cmp ebx, 3
    jb .mk
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hello, 5, WS_OP_TEXT
    EVP0 0, 1                               ; exclude sender
    EVROOM 0, _s_chat
    STEPEQ 1, 2
    ACTKEQ 0, MUX_ACT_WANT_WRITE
    ACTIDEQ 0, ID(1)
    ACTIDEQ 1, ID(2)
    ACTARGEQ 1, 7
    CHKRING 1, _x_hello, 7
    CHKRING 2, _x_hello, 7
    TXEQ 0, 0
    ; Host flushed conn #1 fully: only #2 stays level-triggered
    EV 0, MUX_EV_WRITE_READY, ID(1), 0, 7, 0
    STEPEQ 1, 1
    ACTIDEQ 0, ID(2)
    TXEQ 1, 0
    LKUP 1
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_WANT_WRITE
    ASSERT_EQ rax, 0
    ; partial flush keeps the interest alive
    EV 0, MUX_EV_WRITE_READY, ID(2), 0, 3, 0
    STEPEQ 1, 1
    ACTARGEQ 0, 4
    ; PING -> PONG echoed back to the sender only
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hi, 2, WS_OP_PING
    STEPEQ 1, 2   ; #0 (pong) and #2 (backlog)
    ACTIDEQ 0, ID(0)
    CHKRING 0, _x_pong_hi, 4
    ; PONG, unknown kind, stale conn and unknown room are all harmless
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hi, 2, WS_OP_PONG
    EV 1, 99, 0, 0, 0, 0
    EVD 2, MUX_EV_RX_FRAME, 0x900000000, _s_hi, 2, WS_OP_TEXT
    EVD 3, MUX_EV_RX_FRAME, ID(1), _s_hello, 5, WS_OP_TEXT
    EVROOM 3, _s_nope
    STEPEQ 4, 2
    TXEQ 1, 0
    mov rax, [rel _ctx + mux_ctx.stats + mux_stats.rx_frames]
    ASSERT_GE rax, 4
    mov rax, [rel _ctx + mux_ctx.stats + mux_stats.tx_frames]
    ASSERT_GE rax, 3
    ; Null event list / null ctx
    CALLEQ AEGIS_ERR_INVAL, mux_step, _ctx, 0, 1, 0, 0
    CALLEQ AEGIS_ERR_INVAL, mux_step, 0, 0, 0, 0, 0
    FN_EPILOGUE 0

; --- Test 17: Close handshake, HUP / ERR, close grace expiry, on_close hook ---
test_step_close:
    FN_PROLOGUE 0
    SETUP 6, 2
    HOOKS_ON
    mov qword [rel _hk_tls_ret], 1
    xor ebx, ebx
.mk:
    mov edi, ebx
    call t_mkact
    lea rcx, [rel _ids]
    mov rdi, [rcx + rbx * 8]
    lea rsi, [rel _s_chat]
    call t_sub
    inc ebx
    cmp ebx, 4
    jb .mk
    EVD 0, MUX_EV_RX_FRAME, ID(0), _p_close_1000, 2, WS_OP_CLOSE
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_WANT_WRITE   ; Close echo must be flushed first
    CHKRING 0, _x_close1000, 4
    LKUP 0
    ASSERTD [rax + mux_conn.state], MUX_STATE_CLOSING
    lea rdi, [rel _s_chat]
    call t_room
    ASSERTD [rax + mux_room.sub_count], 3
    ASSERT_EQ qword [rel _hk_close_n], 1
    EV 0, MUX_EV_WRITE_READY, ID(0), 0, 4, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTCEQ 0, WS_CLOSE_NORMAL
    ACTFDEQ 0, 100
    LKUP 0
    ASSERT_EQ rax, 0                        ; slot recycled, handle dead
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.active_conns], 3
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.total_closes], 1
    ; HUP: no Close frame, immediate CLOSE_FD
    EV 0, MUX_EV_HUP, ID(1), 0, 0, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTCEQ 0, WS_CLOSE_GOING_AWAY
    ; ERR
    EV 0, MUX_EV_ERR, ID(2), 0, 0, 0
    STEP 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTCEQ 0, WS_CLOSE_INTERNAL_ERR
    ASSERT_EQ qword [rel _hk_close_n], 3
    ; A CLOSING session whose peer never drains is reaped after the grace
    CALLF mux_session_begin_close, _ctx, ID(3), WS_CLOSE_NORMAL
    EV 0, MUX_EV_TICK, 0, 0, 0, 0
    STEPEQ 1, 0
    mov rax, [rel _clock_now]
    mov rcx, MUX_DEFAULT_CLOSE_GRACE_NS
    add rax, rcx
    mov [rel _clock_now], rax
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    FN_EPILOGUE 0

; --- Test 18: rate limit through mux_step -> soft warning then Close 1008 ---
test_step_ratelimit:
    FN_PROLOGUE 0
    SETUP 4, 2
    CALLF mux_ctx_set_ratelimit_defaults, _ctx, 4, 50, 4096, 50, 20
    MKACT 0
    xor ebx, ebx
.ev:
    EVD rbx, MUX_EV_RX_FRAME, ID(0), _s_hello, 5, WS_OP_BINARY
    inc ebx
    cmp ebx, 5
    jb .ev
    STEPEQ 5, 2
    ACTKEQ 0, MUX_ACT_SOFT_WARN   ; frame #4 drained the burst
    ACTKEQ 1, MUX_ACT_WANT_WRITE   ; Close 1008 after frame #5
    CHKRING 0, _x_close1008, 4
    LKUP 0
    mov r12, rax
    ASSERTD [r12 + mux_conn.state], MUX_STATE_CLOSING
    mov eax, [r12 + mux_conn.flags]
    and eax, MUX_CONN_F_SOFT_WARNED
    ASSERT_NE rax, 0
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.ratelimit_drops], 1
    FN_EPILOGUE 0

; --- Test 19: publish ACL enforced per room ---
test_step_acl:
    FN_PROLOGUE 0
    SETUP 4, 2
    MKACT 0
    MKACT 1
    CALLF t_sub, ID(0), _s_chat
    CALLF t_sub, ID(1), _s_chat
    LKUP 0
    mov dword [rax + mux_conn.acl_mask], MUX_ACL_READ | MUX_ACL_SUBSCRIBE
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hello, 5, WS_OP_TEXT
    EVROOM 0, _s_chat
    STEPEQ 1, 1
    CHKRING 0, _x_close1008, 4              ; not allowed to publish
    TXEQ 1, 0   ; nothing leaked to the room
    EVD 0, MUX_EV_RX_FRAME, ID(1), _s_hello, 5, WS_OP_TEXT
    EVROOM 0, _s_chat
    STEP 1
    TXEQ 1, 7   ; #0 left the room: only #1 remains
    lea rdi, [rel _s_chat]
    call t_room
    ASSERTD [rax + mux_room.sub_count], 1
    FN_EPILOGUE 0

; --- Test 20: keepalive PING / PONG, pong timeout eviction, auth token expiry ---
test_step_keepalive:
    FN_PROLOGUE 0
    SETUP 4, 2
    MKACT 0
    MKACT 1
    add qword [rel _clock_now], 5 * NS_MS
    EVD 0, MUX_EV_RX_FRAME, ID(1), _s_hello, 5, WS_OP_BINARY
    STEPEQ 1, 0
    add qword [rel _clock_now], 5 * NS_MS   ; +10 ms: #0 idle, #1 only 5 ms
    EV 0, MUX_EV_TICK, 0, 0, 0, 0
    STEPEQ 1, 1
    ACTIDEQ 0, ID(0)
    CHKRING 0, _x_ping0, 2
    LKUP 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_PING_SENT
    ASSERT_NE rax, 0
    DRAIN 0
    add qword [rel _clock_now], 2 * NS_MS   ; +12 ms: PONG arrives
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hi, 2, WS_OP_PONG
    STEPEQ 1, 0
    LKUP 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_PING_SENT
    ASSERT_EQ rax, 0
    add qword [rel _clock_now], 4 * NS_MS   ; +16 ms: #1 idle 11 ms -> PING
    EV 0, MUX_EV_TICK, 0, 0, 0, 0
    STEPEQ 1, 1
    ACTIDEQ 0, ID(1)
    CHKRING 1, _x_ping0, 2
    add qword [rel _clock_now], 6 * NS_MS   ; +22 ms: #1 never answered
    STEPEQ 1, 2
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.timeout_evicts], 1
    CHKRING 1, _x_ping_close1001, 6
    LKUP 1
    ASSERTD [rax + mux_conn.state], MUX_STATE_CLOSING
    DRAIN 1
    DRAIN 0
    EV 0, MUX_EV_WRITE_READY, ID(1), 0, 0, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTCEQ 0, WS_CLOSE_GOING_AWAY
    ; Authenticated session whose token expired is closed with 1008
    SETUP 4, 2
    MKACT 0
    AUTHZ ID(0), _pl_exp2
    ASSERT_EQ rax, AEGIS_OK
    mov qword [rel _clock_now], 2000000000
    EV 0, MUX_EV_TICK, 0, 0, 0, 0
    STEPEQ 1, 1
    CHKRING 0, _x_close1008, 4
    ASSERT_EQ qword [rel _ctx + mux_ctx.stats + mux_stats.timeout_evicts], 1
    mov rax, [rel _ctx + mux_ctx.stats + mux_stats.auth_failures]
    ASSERT_GE rax, 1
    FN_EPILOGUE 0

; --- Test 21: flush hook, rx overflow, rx hook, bridge relay via mux_step ---
test_step_hooks_and_limits:
    FN_PROLOGUE 0
    SETUP 4, 2
    lea rax, [rel _hk_flush]
    mov [rel _dvt + mux_dispatch_vtable.on_flush_tx], rax
    lea rax, [rel _hk_rx]
    mov [rel _dvt + mux_dispatch_vtable.on_ws_rx_frame], rax
    CALLF mux_ctx_set_dispatch, _ctx, _dvt
    MKACT 0
    MKACT 1
    CALLF mux_room_unicast, _ctx, ID(0), WS_OP_TEXT, _s_hello, 5
    mov qword [rel _flush_ret], 3           ; socket accepts 3 bytes per call
    EV 0, MUX_EV_WRITE_READY, ID(0), 0, 0, 0
    STEPEQ 1, 1
    ACTARGEQ 0, 4
    ASSERT_EQ qword [rel _flush_len], 7
    movzx eax, byte [rel _flush_buf]
    ASSERT_EQ rax, 0x81
    EV 0, MUX_EV_WRITE_READY, ID(0), 0, 0, 0
    EVP0 0, 2                               ; host only offers a 2-byte chunk
    STEP 1
    ASSERT_EQ qword [rel _flush_len], 2
    ACTARGEQ 0, 2
    mov qword [rel _flush_ret], 100
    EV 0, MUX_EV_WRITE_READY, ID(0), 0, 0, 0
    STEPEQ 1, 0
    TXEQ 0, 0
    LKUP 0
    mov eax, [rax + mux_conn.flags]
    and eax, MUX_CONN_F_WANT_WRITE
    ASSERT_EQ rax, 0
    ; Flush failure hard-closes the connection (Close 1011 reported)
    CALLF mux_room_unicast, _ctx, ID(0), WS_OP_TEXT, _s_hello, 5
    mov qword [rel _flush_ret], -1
    EV 0, MUX_EV_WRITE_READY, ID(0), 0, 0, 0
    STEPEQ 1, 1
    ACTKEQ 0, MUX_ACT_CLOSE_FD
    ACTCEQ 0, WS_CLOSE_INTERNAL_ERR
    ; Protocol hook receives plain frames that are not for a room
    EVD 0, MUX_EV_RX_FRAME, ID(1), _s_hello, 5, WS_OP_BINARY
    STEP 1
    ASSERT_EQ qword [rel _hk_rx_n], 1
    ASSERT_EQ qword [rel _hk_rx_op], WS_OP_BINARY
    ; Bridged peers: frames flow to the partner instead
    MKACT 2
    CALLEQ AEGIS_OK, mux_bridge_pair, _ctx, ID(1), ID(2)
    EVD 0, MUX_EV_RX_FRAME, ID(1), _s_hello, 5, WS_OP_BINARY
    STEP 1
    ASSERT_EQ qword [rel _hk_rx_n], 1
    CHKRING 2, _x_hello_bin, 7
    ; RX ring overflow -> Close 1009, ring never grows past its capacity
    SETUP 2, 1
    MKACT 0
    EVD 0, MUX_EV_READ_READY, ID(0), _bigsrc, 5000, 0
    STEP 1
    CHKRING 0, _x_close1009, 4
    LKUP 0
    ASSERT_EQ qword [rax + mux_conn.rx_ring + aegis_ring.count], 0
    ASSERTD [rax + mux_conn.state], MUX_STATE_CLOSING
    FN_EPILOGUE 0

; --- Test 22: callee-saved register preservation ---
%macro SENTINELS 0
    mov rbx, 0x1111222233334444
    mov rbp, 0x5555666677778888
    mov r12, 0x9999AAAABBBBCCCC
    mov r13, 0xDDDDEEEEFFFF0001
    mov r14, 0x123456789ABCDEF0
    mov r15, 0x0FEDCBA987654321
%endmacro
%macro CHECK_SENTINELS 0
    mov rax, 0x1111222233334444
    ASSERT_EQ rbx, rax
    mov rax, 0x5555666677778888
    ASSERT_EQ rbp, rax
    mov rax, 0x9999AAAABBBBCCCC
    ASSERT_EQ r12, rax
    mov rax, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r13, rax
    mov rax, 0x123456789ABCDEF0
    ASSERT_EQ r14, rax
    mov rax, 0x0FEDCBA987654321
    ASSERT_EQ r15, rax
%endmacro

test_abi_callee_saved:
    FN_PROLOGUE 0
    WIN64_SAVE_XMM6_15
    SETUP 4, 2
    MKACT 0
    MKACT 1
    CALLF t_sub, ID(0), _s_chat
    CALLF t_sub, ID(1), _s_chat
%if AEGIS_WIN64
    mov rax, 0x0F1E2D3C4B5A6978
    movq xmm6, rax
    movq xmm15, rax
%endif
    SENTINELS
    CALLF mux_fnv1a_hash, _s_chat, 4
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_room_lookup, _ctx, _s_chat, 4
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_bucket_init, _bucket, 8, 50, 100, 50, 1000
    CALLF mux_bucket_consume, _bucket, 1, 1, 1000
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_ws_encode_frame, _bigout, 64, WS_OP_TEXT, _s_hello, 5
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_auth_extract_token, _hdr_ok, 14, 0, _slice
    CHECK_SENTINELS
    SENTINELS
    CALLF t_verify_with, _pl_ok, _key, KEY_LEN
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_room_unicast, _ctx, ID(0), WS_OP_TEXT, _s_hello, 5
    CHECK_SENTINELS
    SENTINELS
    CALLF mux_acl_check, _ctx, ID(0), MUX_ACL_READ, 0
    CHECK_SENTINELS
    SENTINELS
    lea rdi, [rel _s_chat]
    call t_room
    CALLF mux_room_broadcast, _ctx, rax, 0, WS_OP_TEXT, _s_hello, 5
    CHECK_SENTINELS
    SENTINELS
    EVD 0, MUX_EV_RX_FRAME, ID(0), _s_hi, 2, WS_OP_PING
    STEP 1
    CHECK_SENTINELS
    SENTINELS
    lea rdi, [rel _ctx]
    call mux_check_timeouts
    CHECK_SENTINELS
%if AEGIS_WIN64
    movq rax, xmm6
    mov rcx, 0x0F1E2D3C4B5A6978
    ASSERT_EQ rax, rcx
    movq rax, xmm15
    ASSERT_EQ rax, rcx
%endif
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 0

; ============================================================================
; Main
; ============================================================================
global aegis_main
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "server_mux (Rooms, Auth/ACL, Token Bucket, Backpressure, Event Loop)"
    TEST_RUN "info_and_config",              test_info_and_config
    TEST_RUN "session_aba_generation",       test_session_aba
    TEST_RUN "session_fsm",                  test_fsm
    TEST_RUN "fnv1a_and_room_pool_chains",   test_fnv_and_room_pool
    TEST_RUN "subscribe_acl_limits",         test_subscribe
    TEST_RUN "unicast_and_broadcast",        test_unicast_broadcast
    TEST_RUN "ws_frame_close_encoding",      test_ws_encode
    TEST_RUN "backpressure_primitives",      test_backpressure
    TEST_RUN "token_bucket",                 test_token_bucket
    TEST_RUN "ratelimit_conn_room",          test_ratelimit_ctx
    TEST_RUN "auth_extract_token",           test_auth_extract
    TEST_RUN "auth_hmac_verify_expiry",      test_auth_verify
    TEST_RUN "authorize_and_acl_check",      test_authorize_acl
    TEST_RUN "relay_bridge",                 test_bridge
    TEST_RUN "step_handshake_fsm",           test_step_handshake
    TEST_RUN "step_frame_routing",           test_step_frames
    TEST_RUN "step_close_handshake",         test_step_close
    TEST_RUN "step_ratelimit_close",         test_step_ratelimit
    TEST_RUN "step_publish_acl",             test_step_acl
    TEST_RUN "step_keepalive_timeouts",      test_step_keepalive
    TEST_RUN "step_hooks_and_limits",        test_step_hooks_and_limits
    TEST_RUN "abi_callee_saved_regs",        test_abi_callee_saved
    TEST_SUITE_END
    FN_EPILOGUE 0
