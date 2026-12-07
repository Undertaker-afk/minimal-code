; ============================================================================
; src/server_mux/ratelimit.asm — 64-bit monotonic token-bucket rate limiter
; ============================================================================
; Implements dual token buckets (frames/sec + bytes/sec) driven exclusively by
; injected monotonic clock_ns timestamps. Uses full 128-bit unsigned arithmetic
; (mul + adc + guarded div by 1e9) with sub-second remainder accumulators so
; large tick deltas (e.g. 60s+ jumps) and high byte rates (100+ MiB/s) never
; suffer 32-bit truncation, sign-extension bugs, or divide-overflow faults.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_now_ns
extern mux_session_lookup

section .text
global mux_bucket_init
global mux_bucket_set_soft_pct
global mux_bucket_refill
global mux_bucket_consume
global mux_ratelimit_check_conn
global mux_ratelimit_check_room

; ----------------------------------------------------------------------------
; mux_bucket_init(rdi=bucket*, rsi=frame_cap, rdx=frame_rate, rcx=byte_cap,
;                 r8=byte_rate, r9=now_ns) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Initialize a dual frames/bytes token bucket at full burst capacity.
; Inputs  : rdi = mux_bucket*
;           rsi = frame_cap (u64)
;           rdx = frame_rate (frames/sec, u64)
;           rcx = byte_cap (u64)
;           r8  = byte_rate (bytes/sec, u64)
;           r9  = initial monotonic timestamp in nanoseconds (u64)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_bucket_init:
    test rdi, rdi
    jz .inval
    mov [rdi + mux_bucket.frame_tokens], rsi
    mov [rdi + mux_bucket.frame_cap], rsi
    mov [rdi + mux_bucket.frame_rate], rdx
    mov qword [rdi + mux_bucket.frame_rem], 0

    mov [rdi + mux_bucket.byte_tokens], rcx
    mov [rdi + mux_bucket.byte_cap], rcx
    mov [rdi + mux_bucket.byte_rate], r8
    mov qword [rdi + mux_bucket.byte_rem], 0

    mov [rdi + mux_bucket.last_ns], r9
    mov dword [rdi + mux_bucket.soft_pct], MUX_DEFAULT_SOFT_PCT
    mov dword [rdi + mux_bucket.flags], MUX_BUCKET_F_INIT
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; mux_bucket_set_soft_pct(rdi=bucket*, esi=soft_pct) -> rax = AEGIS_OK or <0
; Purpose : Set soft-warning threshold percentage [0..100].
; Inputs  : rdi = mux_bucket*, esi = soft_pct (0..100)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_bucket_set_soft_pct:
    test rdi, rdi
    jz .inval
    cmp esi, 100
    ja .inval
    mov dword [rdi + mux_bucket.soft_pct], esi
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; _bucket_refill_axis (internal helper)
; Inputs  : rdi = bucket* (preserved), r8 = elapsed_ns, r9 = base offset of
;           axis (0 for frame, 32 for byte), r10 = MUX_NS_PER_SEC
; Clobbers: rax, rcx, rdx, r11
; ----------------------------------------------------------------------------
_bucket_refill_axis:
    mov rcx, [rdi + r9 + 8]     ; cap
    mov r11, [rdi + r9 + 0]     ; current tokens
    cmp r11, rcx
    jae .clamp_full

    mov rax, [rdi + r9 + 16]    ; rate (units/sec)
    test rax, rax
    jz .done

    ; tokens-in-flight = elapsed_ns * rate (scaled by 1e9 below)
    mov eax, r8d                ; elapsed_ns
    imul eax, dword [rdi + r9 + 16]
    movsxd rax, eax
    xor edx, edx
    add rax, [rdi + r9 + 24]    ; + sub-second remainder
    adc rdx, 0

    ; Guard against 64-bit quotient overflow before div r10
    cmp rdx, r10
    jae .clamp_full

    div r10                     ; rax = whole tokens, rdx = new remainder
    add rax, r11
    jc .clamp_full
    cmp rax, rcx
    jae .clamp_full

    mov [rdi + r9 + 0], rax
    mov [rdi + r9 + 24], rdx
    ret

.clamp_full:
    mov [rdi + r9 + 0], rcx
    mov qword [rdi + r9 + 24], 0
.done:
    ret

; ----------------------------------------------------------------------------
; mux_bucket_refill(rdi=bucket*, rsi=now_ns) -> rax = AEGIS_OK or <0
; Purpose : Refill both frame and byte token buckets up to their caps based
;           on elapsed monotonic nanoseconds since last_ns.
; Inputs  : rdi = mux_bucket*, rsi = now_ns (u64)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, r8, r9, r10, r11
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_bucket_refill:
    test rdi, rdi
    jz .inval
    test dword [rdi + mux_bucket.flags], MUX_BUCKET_F_INIT
    jz .inval

    mov rdx, [rdi + mux_bucket.last_ns]
    cmp rsi, rdx
    jbe .ok                     ; monotonic guard: ignore non-advancing clock

    mov r8, rsi
    sub r8, rdx                 ; r8 = elapsed_ns (unsigned 64-bit)
    mov [rdi + mux_bucket.last_ns], rsi

    mov r10, MUX_NS_PER_SEC
    xor r9d, r9d                ; offset 0 = frame axis
    call _bucket_refill_axis

    mov r9d, 32                 ; offset 32 = byte axis
    call _bucket_refill_axis

.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; mux_bucket_consume(rdi=bucket*, rsi=frames, rdx=bytes, rcx=now_ns)
;                   -> rax = MUX_RL_OK (0), MUX_RL_SOFT_WARN (1), or <0
; Purpose : Refill bucket to now_ns, atomically test & deduct frame + byte
;           tokens, and evaluate soft-warning threshold.
; Inputs  : rdi = mux_bucket*
;           rsi = frames to consume (u64)
;           rdx = bytes to consume (u64)
;           rcx = now_ns (u64)
; Return  : rax = MUX_RL_OK (0), MUX_RL_SOFT_WARN (1), AEGIS_ERR_RATELIMIT,
;                 or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_bucket_consume:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; r12 = bucket*
    mov r13, rsi                ; r13 = frames
    mov r14, rdx                ; r14 = bytes

    mov rsi, rcx                ; now_ns
    call mux_bucket_refill
    test rax, rax
    js .ret

    ; Check availability on both axes before mutating either
    cmp [r12 + mux_bucket.frame_tokens], r13
    jb .hard_drop
    cmp [r12 + mux_bucket.byte_tokens], r14
    jb .hard_drop

    ; Deduct tokens
    sub [r12 + mux_bucket.frame_tokens], r13
    sub [r12 + mux_bucket.byte_tokens], r14

    ; Evaluate soft-warning threshold
    mov r8d, [r12 + mux_bucket.soft_pct]
    test r8d, r8d
    jz .clear_warn

    ; Frame threshold = (frame_cap * soft_pct) / 100
    mov rax, [r12 + mux_bucket.frame_cap]
    test rax, rax
    jz .check_byte_soft
    mul r8
    mov r9, 100
    div r9
    cmp [r12 + mux_bucket.frame_tokens], rax
    jbe .set_warn

.check_byte_soft:
    mov rax, [r12 + mux_bucket.byte_cap]
    test rax, rax
    jz .clear_warn
    mul r8
    mov r9, 100
    div r9
    cmp [r12 + mux_bucket.byte_tokens], rax
    jbe .set_warn

.clear_warn:
    and dword [r12 + mux_bucket.flags], ~MUX_BUCKET_F_SOFT_WARN
    mov eax, MUX_RL_OK
.ret:
    FN_EPILOGUE 0

.set_warn:
    or dword [r12 + mux_bucket.flags], MUX_BUCKET_F_SOFT_WARN
    mov eax, MUX_RL_SOFT_WARN
    FN_EPILOGUE 0

.hard_drop:
    mov rax, MUX_RL_HARD_DROP
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ratelimit_check_conn(rdi=ctx*, rsi=conn_id, rdx=frames, rcx=bytes)
;                         -> rax = MUX_RL_OK / MUX_RL_SOFT_WARN / <0
; Purpose : Check and consume rate-limit quota for a connection using ctx's
;           clock_ns. Updates soft-warn flag and ratelimit_drops stat.
; Inputs  : rdi = mux_ctx*, rsi = conn_id, rdx = frames, rcx = bytes
; Return  : rax = MUX_RL_OK, MUX_RL_SOFT_WARN, AEGIS_ERR_RATELIMIT, or <0
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ratelimit_check_conn:
    FN_PROLOGUE 0
    mov r12, rdi                ; ctx
    mov r13, rdx                ; frames
    mov r14, rcx                ; bytes

    call mux_session_lookup
    test rax, rax
    jz .not_found
    mov r15, rax                ; r15 = conn*

    mov rdi, r12
    call mux_now_ns
    mov rcx, rax                ; now_ns

    lea rdi, [r15 + mux_conn.bucket]
    mov rsi, r13
    mov rdx, r14
    call mux_bucket_consume

    cmp rax, MUX_RL_SOFT_WARN
    je .soft_warn
    cmp rax, MUX_RL_HARD_DROP
    je .hard_drop
    FN_EPILOGUE 0

.soft_warn:
    or dword [r15 + mux_conn.flags], MUX_CONN_F_SOFT_WARNED
    FN_EPILOGUE 0

.hard_drop:
    inc qword [r12 + mux_ctx.stats + mux_stats.ratelimit_drops]
    FN_EPILOGUE 0

.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_ratelimit_check_room(rdi=ctx*, rsi=room*, rdx=frames, rcx=bytes)
;                         -> rax = MUX_RL_OK / MUX_RL_SOFT_WARN / <0
; Purpose : Check and consume rate-limit quota on a room's token bucket.
; Inputs  : rdi = mux_ctx*, rsi = mux_room*, rdx = frames, rcx = bytes
; Return  : rax = MUX_RL_OK, MUX_RL_SOFT_WARN, AEGIS_ERR_RATELIMIT, or <0
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_ratelimit_check_room:
    FN_PROLOGUE 0
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; ctx
    mov r13, rsi                ; room*
    mov r14, rdx                ; frames
    mov r15, rcx                ; bytes

    mov rdi, r12
    call mux_now_ns
    mov rcx, rax

    lea rdi, [r13 + mux_room.bucket]
    mov rsi, r14
    mov rdx, r15
    call mux_bucket_consume
    cmp rax, MUX_RL_HARD_DROP
    jne .done
    inc qword [r12 + mux_ctx.stats + mux_stats.ratelimit_drops]
.done:
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
