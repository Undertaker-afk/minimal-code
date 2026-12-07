; ============================================================================
; src/server_mux/server_mux.inc — AegisWS server_mux structs & constants
; ============================================================================
; Shared definitions for the WebSocket Multi-Room Pub/Sub Router, Session
; Registry, Token-Bucket Rate Limiter, Backpressure Eviction, Auth/ACL, and
; Deterministic Event-Loop Dispatcher.
;
; ISA: x86-64 + SSE2 only | NASM | Dual-ABI via core/abi.inc (SysV internal)
; ============================================================================
%ifndef AEGIS_SERVER_MUX_INC
%define AEGIS_SERVER_MUX_INC

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; Magic, versioning, and invalid sentinel constants
; ----------------------------------------------------------------------------
%define MUX_CTX_MAGIC               0x58554D41  ; 'AMUX'
%define MUX_VERSION                 1
%define MUX_INVALID_IDX             0xFFFFFFFF
%define MUX_INVALID_CONN_ID         0

; ----------------------------------------------------------------------------
; Pool, room, and buffer capacity constants
; ----------------------------------------------------------------------------
%define MUX_MAX_ROOM_NAME           64
%define MUX_MAX_ROOMS_PER_CONN      16
%define MUX_MAX_SUBS_PER_ROOM       64
%define MUX_ROOM_HASH_BUCKETS       64          ; must be power of 2
%define MUX_ROOM_HASH_MASK          (MUX_ROOM_HASH_BUCKETS - 1)
%define MUX_MAX_SUBJECT_LEN         32
%define MUX_SCRATCH_SIZE            16384
%define MUX_DEFAULT_RING_CAP        4096
%define MUX_DEFAULT_HIGH_WATER      3072

; ----------------------------------------------------------------------------
; Default timing constants (nanoseconds)
; ----------------------------------------------------------------------------
%define MUX_NS_PER_SEC              1000000000
%define MUX_DEFAULT_HS_TIMEOUT_NS   10000000000 ; 10 s
%define MUX_DEFAULT_IDLE_TIMEOUT_NS 60000000000 ; 60 s
%define MUX_DEFAULT_PONG_TIMEOUT_NS 15000000000 ; 15 s
%define MUX_DEFAULT_CLOSE_GRACE_NS  5000000000  ; 5 s

; ----------------------------------------------------------------------------
; Default token-bucket rate limiter settings
; ----------------------------------------------------------------------------
%define MUX_DEFAULT_FRAME_CAP       64
%define MUX_DEFAULT_FRAME_RATE      32          ; frames / sec
%define MUX_DEFAULT_BYTE_CAP        262144      ; 256 KiB burst
%define MUX_DEFAULT_BYTE_RATE       131072      ; 128 KiB / sec
%define MUX_DEFAULT_SOFT_PCT        20          ; warn below 20% capacity

; ----------------------------------------------------------------------------
; FNV-1a 64-bit hash parameters
; ----------------------------------------------------------------------------
%define MUX_FNV1A_OFFSET            0xCBF29CE484222325
%define MUX_FNV1A_PRIME             0x00000100000001B3

; ----------------------------------------------------------------------------
; Connection Lifecycle FSM States (mux_conn.state)
; ----------------------------------------------------------------------------
%define MUX_STATE_FREE              0
%define MUX_STATE_TCP_INIT          1
%define MUX_STATE_TLS_HS            2
%define MUX_STATE_WS_UPGRADE        3
%define MUX_STATE_ACTIVE            4
%define MUX_STATE_CLOSING           5
%define MUX_STATE_DEAD              6

; ----------------------------------------------------------------------------
; Connection Flags (mux_conn.flags)
; ----------------------------------------------------------------------------
%define MUX_CONN_F_AUTHENTICATED    (1 << 0)
%define MUX_CONN_F_PING_SENT        (1 << 1)
%define MUX_CONN_F_CLOSE_SENT       (1 << 2)
%define MUX_CONN_F_HARD_DROP        (1 << 3)
%define MUX_CONN_F_BRIDGED          (1 << 4)
%define MUX_CONN_F_SOFT_WARNED      (1 << 5)
%define MUX_CONN_F_WANT_READ        (1 << 6)
%define MUX_CONN_F_WANT_WRITE       (1 << 7)
%define MUX_CONN_F_IS_TLS           (1 << 8)
%define MUX_CONN_F_REENCRYPT        (1 << 9)

; ----------------------------------------------------------------------------
; Room Flags (mux_room.flags)
; ----------------------------------------------------------------------------
%define MUX_ROOM_F_ACTIVE           (1 << 0)
%define MUX_ROOM_F_REENCRYPT        (1 << 1)
%define MUX_ROOM_F_PRIVATE          (1 << 2)

; ----------------------------------------------------------------------------
; Bucket Flags (mux_bucket.flags)
; ----------------------------------------------------------------------------
%define MUX_BUCKET_F_INIT           (1 << 0)
%define MUX_BUCKET_F_SOFT_WARN      (1 << 1)

; ----------------------------------------------------------------------------
; Rate-limit return codes
; ----------------------------------------------------------------------------
%define MUX_RL_OK                   0
%define MUX_RL_SOFT_WARN            1
%define MUX_RL_HARD_DROP            AEGIS_ERR_RATELIMIT

; ----------------------------------------------------------------------------
; ACL Permission Bitmasks
; ----------------------------------------------------------------------------
%define MUX_ACL_NONE                0
%define MUX_ACL_READ                (1 << 0)
%define MUX_ACL_PUBLISH             (1 << 1)
%define MUX_ACL_SUBSCRIBE           (1 << 2)
%define MUX_ACL_BRIDGE              (1 << 3)
%define MUX_ACL_ADMIN_REKEY         (1 << 4)
%define MUX_ACL_ALL                 0x1F

; ----------------------------------------------------------------------------
; Event Types (mux_event.kind)
; ----------------------------------------------------------------------------
%define MUX_EV_NONE                 0
%define MUX_EV_ACCEPT               1
%define MUX_EV_READ_READY           2
%define MUX_EV_WRITE_READY          3
%define MUX_EV_RX_FRAME             4
%define MUX_EV_ERR                  5
%define MUX_EV_HUP                  6
%define MUX_EV_TICK                 7

; ----------------------------------------------------------------------------
; Action Types emitted by mux_step (mux_action.kind)
; ----------------------------------------------------------------------------
%define MUX_ACT_NONE                0
%define MUX_ACT_WANT_READ           1
%define MUX_ACT_WANT_WRITE          2
%define MUX_ACT_CLOSE_FD            3
%define MUX_ACT_SOFT_WARN           4

; ----------------------------------------------------------------------------
; Auth claim flags
; ----------------------------------------------------------------------------
%define MUX_CLAIM_F_HAS_SUB         (1 << 0)
%define MUX_CLAIM_F_HAS_EXP         (1 << 1)
%define MUX_CLAIM_F_HAS_ACL         (1 << 2)
%define MUX_CLAIM_F_HAS_ROOM        (1 << 3)

; ============================================================================
; Struct: mux_bucket (80 bytes, 16-byte aligned)
; ----------------------------------------------------------------------------
; 64-bit monotonic clock_ns-driven dual token bucket (frames/s & bytes/s) with
; sub-second nanosecond remainder accumulators to prevent tick-rounding drift.
; ============================================================================
struc mux_bucket
    .frame_tokens:  resq 1      ; 0:  available integer frame tokens
    .frame_cap:     resq 1      ; 8:  burst ceiling in frames
    .frame_rate:    resq 1      ; 16: refill rate in frames/second
    .frame_rem:     resq 1      ; 24: sub-second remainder (< 1e9)
    .byte_tokens:   resq 1      ; 32: available integer byte tokens
    .byte_cap:      resq 1      ; 40: burst ceiling in bytes
    .byte_rate:     resq 1      ; 48: refill rate in bytes/second
    .byte_rem:      resq 1      ; 56: sub-second remainder (< 1e9)
    .last_ns:       resq 1      ; 64: last refill monotonic timestamp (ns)
    .soft_pct:      resd 1      ; 72: soft-warning threshold % [0..100]
    .flags:         resd 1      ; 76: MUX_BUCKET_F_*
endstruc
%define MUX_BUCKET_SIZE 80

; ============================================================================
; Struct: mux_conn (512 bytes, 16-byte aligned)
; ----------------------------------------------------------------------------
; Represents one connection slot in the session pool. conn_id encodes
; (generation << 32) | slot_idx to prevent ABA reuse bugs.
; ============================================================================
struc mux_conn
    .conn_id:        resq 1     ; 0:  generation-tagged 64-bit connection ID
    .fd:             resq 1     ; 8:  OS socket fd or -1 for in-memory
    .generation:     resd 1     ; 16: non-zero slot generation counter
    .slot_idx:       resd 1     ; 20: index in mux_ctx.conns
    .state:          resd 1     ; 24: MUX_STATE_*
    .flags:          resd 1     ; 28: MUX_CONN_F_*
    .acl_mask:       resd 1     ; 32: MUX_ACL_* granted permissions
    .close_code:     resw 1     ; 36: RFC 6455 close code (1000/1001/1008...)
    .auth_sub_len:   resw 1     ; 38: byte length of auth_subject
    .tls_hs_ctx:     resq 1     ; 40: external TLS 1.3 handshake ctx ptr
    .ws_rx_state:    resq 1     ; 48: external WS RX parser state ptr
    .reenc_tx_queue: resq 1     ; 56: external re-encryption TX queue ptr
    .user_ctx:       resq 1     ; 64: caller-owned context pointer
    .bridge_conn_id: resq 1     ; 72: paired relay-bridge peer conn_id or 0
    .created_ns:     resq 1     ; 80: allocation timestamp (ns)
    .last_rx_ns:     resq 1     ; 88: last RX activity timestamp (ns)
    .last_tx_ns:     resq 1     ; 96: last TX activity timestamp (ns)
    .ping_sent_ns:   resq 1     ; 104: timestamp when keepalive PING sent
    .deadline_ns:    resq 1     ; 112: handshake or close grace deadline (ns)
    .auth_exp_ns:    resq 1     ; 120: token expiry timestamp (ns)
    .room_bitmask:   resq 1     ; 128: fast bitmask for room slots 0..63
    .room_count:     resd 1     ; 136: active room subscriptions
    .next_free_idx:  resd 1     ; 140: intrusive free-list link
    .rx_ring:        resb AEGIS_RING_SIZE    ; 144..191 (48B)
    .tx_ring:        resb AEGIS_RING_SIZE    ; 192..239 (48B)
    .bucket:         resb MUX_BUCKET_SIZE    ; 240..319 (80B)
    .room_indices:   resd MUX_MAX_ROOMS_PER_CONN ; 320..383 (64B)
    .auth_subject:   resb MUX_MAX_SUBJECT_LEN    ; 384..415 (32B)
    .rx_frames:      resq 1     ; 416: per-connection RX frame counter
    .tx_frames:      resq 1     ; 424: per-connection TX frame counter
    .rx_bytes:       resq 1     ; 432: per-connection RX byte counter
    .tx_bytes:       resq 1     ; 440: per-connection TX byte counter
    .reserved:       resb 64    ; 448..511: reserved / cache padding
endstruc
%define MUX_CONN_SIZE 512

; ============================================================================
; Struct: mux_room (768 bytes, 16-byte aligned)
; ----------------------------------------------------------------------------
; Named pub/sub room with FNV-1a hash chain, subscriber conn_id list, ACL
; requirements, and per-room token bucket.
; ============================================================================
struc mux_room
    .room_id:      resd 1       ; 0:  room slot index
    .flags:        resd 1       ; 4:  MUX_ROOM_F_*
    .name_hash:    resq 1       ; 8:  FNV-1a 64-bit hash of room name
    .name_len:     resd 1       ; 16: byte length of room name
    .next_chain:   resd 1       ; 20: next room slot in FNV bucket chain
    .sub_count:    resd 1       ; 24: active subscriber count
    .sub_cap:      resd 1       ; 28: MUX_MAX_SUBS_PER_ROOM (64)
    .acl_required: resd 1       ; 32: required MUX_ACL_* bits
    .next_free:    resd 1       ; 36: free-list link when inactive
    .created_ns:   resq 1       ; 40: creation timestamp (ns)
    .msg_count:    resq 1       ; 48: total messages broadcast
    .byte_count:   resq 1       ; 56: total payload bytes broadcast
    .evict_count:  resq 1       ; 64: slow subscribers evicted in this room
    .name:         resb MUX_MAX_ROOM_NAME       ; 72..135 (64B)
    .bucket:       resb MUX_BUCKET_SIZE         ; 136..215 (80B)
    .subs:         resq MUX_MAX_SUBS_PER_ROOM   ; 216..727 (512B)
    .reserved:     resb 40      ; 728..767: padding to 768B
endstruc
%define MUX_ROOM_SIZE 768

; ============================================================================
; Struct: mux_event (48 bytes)
; ----------------------------------------------------------------------------
; Input readiness or frame event passed into mux_step().
; ============================================================================
struc mux_event
    .kind:      resd 1          ; 0:  MUX_EV_*
    .flags:     resd 1          ; 4:  WS_OP_* or event-specific flags
    .conn_id:   resq 1          ; 8:  target connection ID (0 for ACCEPT/TICK)
    .data_ptr:  resq 1          ; 16: input payload/buffer pointer
    .data_len:  resq 1          ; 24: input payload/buffer length
    .param0:    resq 1          ; 32: fd / max_write / opcode
    .param1:    resq 1          ; 40: room_slice* / exclude flag / user_ctx
endstruc
%define MUX_EVENT_SIZE 48

; ============================================================================
; Struct: mux_action (32 bytes)
; ----------------------------------------------------------------------------
; Output socket/scheduler readiness descriptor emitted by mux_step().
; ============================================================================
struc mux_action
    .kind:      resd 1          ; 0:  MUX_ACT_*
    .code:      resd 1          ; 4:  close code or status reason
    .conn_id:   resq 1          ; 8:  connection ID
    .fd:        resq 1          ; 16: socket fd
    .arg:       resq 1          ; 24: pending bytes or extra metadata
endstruc
%define MUX_ACTION_SIZE 32

; ============================================================================
; Struct: mux_dispatch_vtable (64 bytes)
; ----------------------------------------------------------------------------
; Optional protocol/transport dispatch hooks invoked by mux_loop & router.
; All callbacks follow canonical SysV AMD64 convention. Null pointers fall
; back to built-in standalone behavior.
; ============================================================================
struc mux_dispatch_vtable
    .on_tls_step:     resq 1    ; 0:  (ctx*, conn*) -> 0=stay, 1=done, <0=err
    .on_ws_upgrade:   resq 1    ; 8:  (ctx*, conn*) -> 0=stay, 1=done, <0=err
    .on_ws_rx_frame:  resq 1    ; 16: (ctx*, conn*, ptr, len, opcode) -> status
    .on_ws_tx_encode: resq 1    ; 24: (ctx*, conn*, op, pt, len, out, cap) -> len/<0
    .on_reencrypt:    resq 1    ; 32: (ctx*, src*, dst*, pt, len, out, cap) -> len/<0
    .on_close:        resq 1    ; 40: (ctx*, conn*, close_code) -> void
    .on_flush_tx:     resq 1    ; 48: (ctx*, conn*, ptr, len) -> sent/<0
    .hook_ctx:        resq 1    ; 56: caller opaque pointer
endstruc
%define MUX_DISPATCH_VTABLE_SIZE 64

; ============================================================================
; Struct: mux_auth_claims (64 bytes)
; ----------------------------------------------------------------------------
; Verified token claims extracted by mux_auth_verify().
; ============================================================================
struc mux_auth_claims
    .acl_mask:  resd 1          ; 0:  granted MUX_ACL_* mask
    .sub_len:   resd 1          ; 4:  subject byte length
    .exp_ns:    resq 1          ; 8:  expiration timestamp (ns)
    .room_hash: resq 1          ; 16: FNV-1a hash of scoped room or 0
    .flags:     resd 1          ; 24: MUX_CLAIM_F_*
    .pad0:      resd 1          ; 28: alignment pad
    .subject:   resb MUX_MAX_SUBJECT_LEN ; 32..63
endstruc
%define MUX_AUTH_CLAIMS_SIZE 64

; ============================================================================
; Struct: mux_stats (96 bytes)
; ----------------------------------------------------------------------------
; Aggregate counters across the mux context lifetime.
; ============================================================================
struc mux_stats
    .active_conns:        resq 1 ; 0
    .total_accepts:       resq 1 ; 8
    .total_closes:        resq 1 ; 16
    .active_rooms:        resq 1 ; 24
    .rx_frames:           resq 1 ; 32
    .tx_frames:           resq 1 ; 40
    .rx_bytes:            resq 1 ; 48
    .tx_bytes:            resq 1 ; 56
    .ratelimit_drops:     resq 1 ; 64
    .backpressure_evicts: resq 1 ; 72
    .auth_failures:       resq 1 ; 80
    .timeout_evicts:      resq 1 ; 88
endstruc
%define MUX_STATS_SIZE 96

; ============================================================================
; Struct: mux_ctx (512 bytes, 16-byte aligned)
; ----------------------------------------------------------------------------
; Master state for one server_mux instance.
; ============================================================================
struc mux_ctx
    .magic:              resd 1 ; 0:  MUX_CTX_MAGIC
    .version:            resd 1 ; 4:  MUX_VERSION
    .flags:              resd 1 ; 8:  context flags
    .max_conns:          resd 1 ; 12: capacity of conns pool
    .max_rooms:          resd 1 ; 16: capacity of rooms pool
    .free_head:          resd 1 ; 20: head of free conn slot list
    .next_gen:           resd 1 ; 24: monotonic generation seed (>= 1)
    .room_free_head:     resd 1 ; 28: head of free room slot list
    .arena_ptr:          resq 1 ; 32: backing aegis_arena*
    .env_cbs:            resq 1 ; 40: aegis_env_cbs* (clock_ns, rng_fill)
    .hash_vtable:        resq 1 ; 48: aegis_hash_vtable* (hmac_sha256)
    .dispatch:           resq 1 ; 56: mux_dispatch_vtable*
    .conns:              resq 1 ; 64: mux_conn[max_conns]
    .rooms:              resq 1 ; 72: mux_room[max_rooms]
    .room_buckets:       resq 1 ; 80: dword[MUX_ROOM_HASH_BUCKETS]
    .ring_mem_base:      resq 1 ; 88: slab for conn rx/tx rings
    .ring_cap:           resq 1 ; 96: per-ring capacity (power of 2)
    .ring_high_water:    resq 1 ; 104: high-water threshold
    .hs_timeout_ns:      resq 1 ; 112: TLS/WS handshake timeout
    .idle_timeout_ns:    resq 1 ; 120: idle ping interval
    .pong_timeout_ns:    resq 1 ; 128: pong response deadline
    .default_frame_cap:  resq 1 ; 136: default token bucket frame burst
    .default_frame_rate: resq 1 ; 144: default token bucket frame/s
    .default_byte_cap:   resq 1 ; 152: default token bucket byte burst
    .default_byte_rate:  resq 1 ; 160: default token bucket byte/s
    .hmac_key_ptr:       resq 1 ; 168: HMAC-SHA256 signing key pointer
    .hmac_key_len:       resq 1 ; 176: HMAC-SHA256 signing key length
    .scratch_buf:        resq 1 ; 184: arena scratch buffer (16 KiB)
    .scratch_cap:        resq 1 ; 192: scratch buffer byte capacity
    .default_soft_pct:   resd 1 ; 200: default soft warning threshold %
    .pad_cfg:            resd 1 ; 204: alignment pad
    .stats:              resb MUX_STATS_SIZE ; 208..303 (96B)
    .reserved:           resb 208            ; 304..511
endstruc
%define MUX_CTX_SIZE 512

; ----------------------------------------------------------------------------
; Action-emitter scratch state kept in mux_ctx.reserved while mux_step runs
; ----------------------------------------------------------------------------
%define MUX_EMIT_PTR                mux_ctx.reserved + 0   ; mux_action* out buffer
%define MUX_EMIT_CAP                mux_ctx.reserved + 8   ; capacity in actions
%define MUX_EMIT_N                  mux_ctx.reserved + 16  ; actions written

%endif
