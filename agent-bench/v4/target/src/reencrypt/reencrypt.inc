; ============================================================================
; reencrypt/reencrypt.inc — AegisWS Streaming Re-Encryption & Epoch Transcryptor
; ============================================================================
; Defines all data structures, constants, flags, state machine codes, and
; callback signatures for the `reencrypt` module (Worker w9).
;
; Depends only on target/core/ headers (abi.inc, types.inc, errors.inc, vtable.inc).
; ============================================================================
%ifndef AEGIS_REENCRYPT_INC
%define AEGIS_REENCRYPT_INC

%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; Module Identification & Magic Constants
; ----------------------------------------------------------------------------
%define REENC_MAGIC                     0x52454E43  ; "RENC"
%define REENC_VERSION_MAJOR             1
%define REENC_VERSION_MINOR             0
%define REENC_VERSION_PATCH             0

; ----------------------------------------------------------------------------
; Capacity & Protocol Limits
; ----------------------------------------------------------------------------
%define REENC_MAX_IOV                   16
%define REENC_DEFAULT_QUEUE_CAP         64
%define REENC_MAX_RETIRED_SLOTS         8
%define REENC_TLS_MAX_PT                TLS_MAX_PLAINTEXT       ; 16384
%define REENC_TLS_MAX_CT                TLS_MAX_CIPHERTEXT      ; 16640
%define REENC_TLS_HDR_LEN               TLS_RECORD_HDR_LEN      ; 5
%define REENC_TLS_TAG_LEN               TLS_AEAD_TAG_LEN        ; 16
%define REENC_TLS_LEGACY_VER            0x0303                  ; TLS 1.2 legacy record version
; Scratch work_buf is carved into three equal regions (R0, R1, R2):
;   R0 = inbound wire record / outbound TLSInnerPlaintext staging
;   R1 = decrypted plaintext chunk / outbound sealed wire record
;   R2 = outbound WebSocket frame under construction / plaintext re-seal copy
%define REENC_WORK_REGION               16896
%define REENC_TLS_MIN_WORK_CAP          (3 * REENC_WORK_REGION)
%define REENC_MAX_CHUNK                 (16384 - 14)            ; max WS payload per outbound TLS record
%define REENC_WS_MAX_HDR                14
%define REENC_WS_CTRL_MAX_LEN           125
%define REENC_DEFAULT_SEQ_LIMIT         0x00000000FFFFFFFF      ; 2^32 - 1 safe default

; ----------------------------------------------------------------------------
; Bridge Lifecycle States (reenc_bridge.state)
; ----------------------------------------------------------------------------
%define REENC_STATE_UNINIT              0
%define REENC_STATE_READY               1
%define REENC_STATE_REKEYING            2
%define REENC_STATE_DRAINING            3
%define REENC_STATE_CLOSED              4
%define REENC_STATE_ERROR               5

; ----------------------------------------------------------------------------
; Bridge Behavioral Flags (reenc_bridge.flags)
; ----------------------------------------------------------------------------
%define REENC_FLAG_INBOUND_MASKED       (1 << 0)    ; Session A WS frames require MASK=1
%define REENC_FLAG_OUTBOUND_MASKED      (1 << 1)    ; Session B WS frames emitted with MASK=1
%define REENC_FLAG_COALESCE_RECORDS     (1 << 2)    ; Coalesce small WS frames into 1 TLS record
%define REENC_FLAG_SPLIT_16K            (1 << 3)    ; Split oversized payloads across 16 KiB TLS records
%define REENC_FLAG_AUTO_REKEY           (1 << 4)    ; Trigger auto-rekey check after seal
%define REENC_FLAG_STRICT_WS_UTF8       (1 << 5)    ; Incremental RFC 3629 UTF-8 validation on TEXT
%define REENC_FLAG_ALLOW_COMP_TOGGLE    (1 << 6)    ; Allow deflate <-> raw policy conversion
%define REENC_FLAG_REDACT_BEARER        (1 << 7)    ; Enable streaming bearer/auth redaction
%define REENC_FLAG_ALLOW_RSV1           (1 << 8)    ; Permit RSV1 bit on inbound WS data frames
%define REENC_FLAG_PASS_CTRL_FRAMES     (1 << 9)    ; Relay Ping/Pong/Close frames to Session B
%define REENC_FLAG_RX_REKEY_PENDING     (1 << 16)   ; Session A sent KeyUpdate; rx_key must be advanced
%define REENC_FLAG_CLOSE_SEEN           (1 << 17)   ; WebSocket Close or TLS close_notify relayed

%define REENC_DEFAULT_FLAGS             (REENC_FLAG_INBOUND_MASKED | REENC_FLAG_SPLIT_16K | REENC_FLAG_STRICT_WS_UTF8 | REENC_FLAG_PASS_CTRL_FRAMES)

; ----------------------------------------------------------------------------
; WebSocket Streaming Sub-States (reenc_ws_meta.stream_state)
; ----------------------------------------------------------------------------
%define REENC_WS_IDLE                   0
%define REENC_WS_NEED_HDR_EMIT          1
%define REENC_WS_STREAMING_PAYLOAD      2

; ----------------------------------------------------------------------------
; Outbound TX Descriptor Slot States (reenc_tx_slot.state)
; ----------------------------------------------------------------------------
%define REENC_SLOT_FREE                 0
%define REENC_SLOT_STAGED_PLAIN         1
%define REENC_SLOT_SEALED               2
%define REENC_SLOT_PARTIAL_DRAIN        3
%define REENC_SLOT_COMMITTED            4
%define REENC_SLOT_RESEAL_PENDING       5

; Slot Flags (reenc_tx_slot.ws_flags)
%define REENC_SLOT_FLAG_PLAIN_RING      (1 << 0)    ; Plaintext bytes backed by plain_ring FIFO
%define REENC_SLOT_FLAG_EXT_PLAIN       (1 << 1)    ; Plaintext bytes backed by external plain_ptr
%define REENC_SLOT_FLAG_CTRL_FRAME      (1 << 2)    ; Control frame (Close/Ping/Pong)
%define REENC_SLOT_FLAG_NO_RESEAL       (1 << 3)    ; Do not re-seal on epoch change

; ----------------------------------------------------------------------------
; Retired Key Slot States (reenc_key_slot.slot_state)
; ----------------------------------------------------------------------------
%define REENC_KEY_EMPTY                 0
%define REENC_KEY_ACTIVE                1
%define REENC_KEY_PENDING               2
%define REENC_KEY_RETIRED               3
%define REENC_KEY_ZEROIZED              4

; ----------------------------------------------------------------------------
; Policy Transform Actions & Compression Operations
; ----------------------------------------------------------------------------
%define REENC_POL_ALLOW                 0
%define REENC_POL_MODIFY                1
%define REENC_POL_DROP                  2
%define REENC_POL_CLOSE                 3

%define REENC_COMP_PASSTHROUGH          0
%define REENC_COMP_FORCE_DECOMPRESS     1
%define REENC_COMP_FORCE_COMPRESS       2
%define REENC_COMP_STRIP_IF_SMALL       3

%define REENC_COMP_OP_DECOMPRESS        0
%define REENC_COMP_OP_COMPRESS          1

; Policy Config Flags (reenc_policy_cfg.flags)
%define REENC_POL_FLAG_REDACT_AUTH      (1 << 0)
%define REENC_POL_FLAG_REDACT_BEARER    (1 << 1)
%define REENC_POL_FLAG_REDACT_COOKIE    (1 << 2)
%define REENC_POL_FLAG_REDACT_APIKEY    (1 << 3)
%define REENC_POL_FLAG_REDACT_ALL       (0x0F)

; ----------------------------------------------------------------------------
; Audit Event Codes & Auto-Rekey Trigger Bits
; ----------------------------------------------------------------------------
%define REENC_REKEY_HIT_BYTES           (1 << 0)
%define REENC_REKEY_HIT_RECORDS         (1 << 1)
%define REENC_REKEY_HIT_SEQ_NEAR        (1 << 2)

%define REENC_AUDIT_EVT_AUTO_REKEY      1
%define REENC_AUDIT_EVT_EPOCH_MIGRATE   2
%define REENC_AUDIT_EVT_CIPHER_SWITCH   3
%define REENC_AUDIT_EVT_KEY_RETIRED     4
%define REENC_AUDIT_EVT_KEY_ZEROIZED    5
%define REENC_AUDIT_EVT_REDACTION       6
%define REENC_AUDIT_EVT_BACKPRESSURE    7

; ----------------------------------------------------------------------------
; Capability Bitmask (returned by reencrypt_capabilities)
; ----------------------------------------------------------------------------
%define REENC_CAP_STREAM_RELAY          (1 << 0)
%define REENC_CAP_IOV_PIPELINE          (1 << 1)
%define REENC_CAP_EPOCH_MIGRATE         (1 << 2)
%define REENC_CAP_CIPHER_SWITCH         (1 << 3)
%define REENC_CAP_PARTIAL_DRAIN         (1 << 4)
%define REENC_CAP_SSE2_MASKING          (1 << 5)
%define REENC_CAP_POLICY_REDACT         (1 << 6)
%define REENC_CAP_COMP_TOGGLE           (1 << 7)
%define REENC_CAP_AUTO_REKEY            (1 << 8)

; ----------------------------------------------------------------------------
; UTF-8 DFA Constants (RFC 3629)
; ----------------------------------------------------------------------------
%define REENC_UTF8_ACCEPT               0
%define REENC_UTF8_REJECT               1

; ============================================================================
; Struct Definitions
; ============================================================================

; ----------------------------------------------------------------------------
; reenc_iov (24 bytes) — Single scatter/gather slice descriptor
; ----------------------------------------------------------------------------
struc reenc_iov
    .ptr:           resq 1      ; +0  base pointer to slice data
    .len:           resq 1      ; +8  slice length in bytes
    .flags:         resd 1      ; +16 slice-level flags
    .reserved:      resd 1      ; +20 alignment pad
endstruc
%define REENC_IOV_SIZE 24

; ----------------------------------------------------------------------------
; reenc_iov_vec (32 bytes) — Cursor-tracked scatter/gather vector
; ----------------------------------------------------------------------------
struc reenc_iov_vec
    .iovs:          resq 1      ; +0  pointer to reenc_iov[count]
    .count:         resq 1      ; +8  number of slices (<= REENC_MAX_IOV)
    .total_bytes:   resq 1      ; +16 precomputed sum of slice lengths
    .cursor_idx:    resd 1      ; +24 active slice index
    .cursor_off:    resd 1      ; +28 byte offset within active slice
endstruc
%define REENC_IOV_VEC_SIZE 32

; ----------------------------------------------------------------------------
; reenc_ws_meta (64 bytes) — WebSocket frame parser / streaming state
; ----------------------------------------------------------------------------
struc reenc_ws_meta
    .fin:           resb 1      ; +0  FIN bit (0 or 1)
    .rsv:           resb 1      ; +1  RSV bits (RSV1=4, RSV2=2, RSV3=1)
    .opcode:        resb 1      ; +2  RFC 6455 opcode (0..15)
    .masked:        resb 1      ; +3  MASK bit (0 or 1)
    .hdr_len:       resb 1      ; +4  encoded header byte length (2..14)
    .in_frag:       resb 1      ; +5  1 if inside fragmented data message
    .msg_opcode:    resb 1      ; +6  initial opcode of fragmented message
    .stream_state:  resb 1      ; +7  REENC_WS_* state
    .mask_key:      resd 1      ; +8  32-bit masking key (wire order)
    .phase:         resd 1      ; +12 current mask rotation phase (0..3)
    .payload_len:   resq 1      ; +16 total frame payload length
    .rem_bytes:     resq 1      ; +24 remaining payload bytes to consume
    .utf8_state:    resd 1      ; +32 incremental UTF-8 DFA state
    .utf8_active:   resd 1      ; +36 1 if UTF-8 validation active on message
    .out_mask_key:  resd 1      ; +40 outbound masking key (if outbound masked)
    .out_phase:     resd 1      ; +44 outbound mask rotation phase
    .msg_bytes:     resq 1      ; +48 cumulative bytes in current WS message
    .reserved:      resq 1      ; +56 pad to 64 bytes
endstruc
%define REENC_WS_META_SIZE 64

; ----------------------------------------------------------------------------
; reenc_policy_cfg (64 bytes) — Payload inspection, redaction & compression hook
; ----------------------------------------------------------------------------
; Callback signatures (SysV AMD64):
;   redact_cb(rdi=ctx, rsi=ws_meta*, rdx=in_ptr, rcx=in_len, r8=out_ptr, r9=out_cap, [rsp+8]=out_len*) -> action
;   compress_cb(rdi=ctx, rsi=op, rdx=in_ptr, rcx=in_len, r8=out_ptr, r9=out_cap) -> out_len or <0 err
; ----------------------------------------------------------------------------
struc reenc_policy_cfg
    .flags:             resq 1  ; +0  REENC_POL_FLAG_*
    .redact_cb:         resq 1  ; +8  optional streaming payload inspect/redact callback
    .redact_ctx:        resq 1  ; +16 opaque pointer passed to redact_cb
    .compress_cb:       resq 1  ; +24 optional deflate/inflate toggle callback
    .compress_ctx:      resq 1  ; +32 opaque pointer passed to compress_cb
    .min_compress_bytes: resq 1 ; +40 threshold below which compression is skipped
    .max_frame_bytes:   resq 1  ; +48 maximum allowed single WS frame payload (0 = unlimited)
    .comp_mode:         resb 1  ; +56 REENC_COMP_*
    .redact_char:       resb 1  ; +57 replacement char (default '*')
    .pad_policy:        resb 1  ; +58 TLS padding alignment (0 = none, else block size shift/bytes)
    .reserved1:         resb 1  ; +59
    .pad_block_size:    resd 1  ; +60 fixed or block padding target
endstruc
%define REENC_POLICY_CFG_SIZE 64

; ----------------------------------------------------------------------------
; reenc_audit_cfg (64 bytes) — Auto-rekey thresholds & audit hooks
; ----------------------------------------------------------------------------
; Callback signatures (SysV AMD64):
;   rekey_cb(rdi=ctx, rsi=bridge*, rdx=trigger_flags) -> status
;   audit_cb(rdi=ctx, rsi=event_code, rdx=val1, rcx=val2) -> void
; ----------------------------------------------------------------------------
struc reenc_audit_cfg
    .auto_rekey_bytes:      resq 1  ; +0  byte threshold on active tx_key (0 = disabled)
    .auto_rekey_records:    resq 1  ; +8  record count threshold on active tx_key (0 = disabled)
    .rekey_cb:              resq 1  ; +16 optional callback invoked when auto-rekey fires
    .rekey_ctx:             resq 1  ; +24 opaque ctx for rekey_cb
    .audit_cb:              resq 1  ; +32 optional audit event sink
    .audit_ctx:             resq 1  ; +40 opaque ctx for audit_cb
    .max_retired_keys:      resd 1  ; +48 max retired slots tracked
    .strict_zeroize:        resd 1  ; +52 1 = immediate verify & zeroize on release
    .pending_rekey_flags:   resq 1  ; +56 latched REENC_REKEY_HIT_* flags
endstruc
%define REENC_AUDIT_CFG_SIZE 64

; ----------------------------------------------------------------------------
; reenc_stats (128 bytes) — Per-bridge traffic, epoch & zeroization counters
; ----------------------------------------------------------------------------
struc reenc_stats
    .bytes_in_ct:       resq 1  ; +0   inbound TLS ciphertext bytes consumed
    .bytes_in_pt:       resq 1  ; +8   inbound plaintext bytes decrypted
    .bytes_out_pt:      resq 1  ; +16  outbound plaintext bytes sealed
    .bytes_out_ct:      resq 1  ; +24  outbound TLS ciphertext bytes emitted
    .records_in:        resq 1  ; +32  inbound TLS records decrypted
    .records_out:       resq 1  ; +40  outbound TLS records sealed
    .ws_frames_in:      resq 1  ; +48  inbound WebSocket frames processed
    .ws_frames_out:     resq 1  ; +56  outbound WebSocket frames emitted
    .ws_ctrl_frames:    resq 1  ; +64  inbound control frames handled
    .epoch_transitions: resq 1  ; +72  total KeyUpdate / epoch migrations
    .cipher_switches:   resq 1  ; +80  live cipher-suite switches
    .frames_resealed:   resq 1  ; +88  queued frames re-encrypted on migration
    .bytes_resealed:    resq 1  ; +96  plaintext bytes re-encrypted on migration
    .keys_retired:      resq 1  ; +104 total superseded keys retired
    .keys_zeroized:     resq 1  ; +112 retired keys securely zeroized
    .policy_redactions: resq 1  ; +120 redactions applied by policy_transform
endstruc
%define REENC_STATS_SIZE 128

; ----------------------------------------------------------------------------
; reenc_tx_slot (64 bytes) — Outbound frame/record metadata descriptor
; ----------------------------------------------------------------------------
struc reenc_tx_slot
    .plain_ptr:         resq 1  ; +0  external plaintext ptr (if REENC_SLOT_FLAG_EXT_PLAIN)
    .plain_len:         resq 1  ; +8  length of unencrypted inner payload (WS hdr+data)
    .ring_offset:       resq 1  ; +16 physical tx_ring tail offset at seal time
    .wire_len:          resq 1  ; +24 total sealed TLS record bytes in tx_ring (5+ct+16)
    .drained_bytes:     resq 1  ; +32 front bytes already flushed to socket [0..wire_len]
    .seq_assigned:      resq 1  ; +40 TLS sequence number used when sealed
    .epoch_id:          resd 1  ; +48 epoch ID under which this slot was sealed
    .cipher_id:         resd 1  ; +52 cipher ID used when sealed
    .state:             resd 1  ; +56 REENC_SLOT_*
    .ws_flags:          resd 1  ; +60 REENC_SLOT_FLAG_* | (real_ct << 8) | (pad_len << 16)
endstruc
%define REENC_TX_SLOT_SIZE 64

; ----------------------------------------------------------------------------
; reenc_tx_queue (128 bytes) — Outbound descriptor ring paired with tx_ring
; ----------------------------------------------------------------------------
struc reenc_tx_queue
    .slots:             resq 1  ; +0   pointer to reenc_tx_slot[cap]
    .cap:               resq 1  ; +8   power-of-two slot capacity
    .head:              resq 1  ; +16  oldest un-committed slot index [0, cap)
    .tail:              resq 1  ; +24  next free slot index [0, cap)
    .count:             resq 1  ; +32  active slots [0, cap]
    .tx_ring:           resq 1  ; +40  aegis_ring* holding sealed TLS wire bytes
    .plain_ring:        resq 1  ; +48  aegis_ring* holding FIFO plaintext for re-seal
    .total_committed:   resq 1  ; +56  cumulative bytes drained to socket
    .total_resealed:    resq 1  ; +64  cumulative slots re-sealed across migrations
    .last_seq:          resq 1  ; +72  last sequence number assigned on tx_key
    .flags:             resq 1  ; +80  queue flags
    .reserved:          resb 40 ; +88  pad to 128 bytes
endstruc
%define REENC_TX_QUEUE_SIZE 128

; ----------------------------------------------------------------------------
; reenc_key_slot (144 bytes) — Retired key tracking slot with drain refcount
; ----------------------------------------------------------------------------
struc reenc_key_slot
    .mat:               resb AEGIS_KEY_MATERIAL_SIZE    ; +0   128B key material
    .slot_state:        resd 1                          ; +128 REENC_KEY_*
    .drain_refcnt:      resd 1                          ; +132 active slots sealed with this key
    .retired_seq:       resq 1                          ; +136 seq reached when retired
endstruc
%define REENC_KEY_SLOT_SIZE 144

; ----------------------------------------------------------------------------
; reenc_bridge (1984 bytes) — Main Session A <-> Session B Re-Encryption Bridge
; ----------------------------------------------------------------------------
; Layout summary:
;   +0    header & vtable pointers (64B)
;   +64   rx_key (128B) + tx_key (128B) = 256B
;   +320  rings, queue, work_buf, coalesce_buf (80B)
;   +400  rx_ws (64B) + tx_ws (64B) = 128B
;   +528  policy (64B) + audit (64B) + stats (128B) = 256B
;   +784  retired_slots[8] (8 * 144B = 1152B)
;   +1936 misc state fields (48B) -> total 1984 bytes (retired slots end at +1936)
; ----------------------------------------------------------------------------
struc reenc_bridge
    .magic:             resd 1                          ; +0    REENC_MAGIC
    .version:           resd 1                          ; +4    packed version
    .state:             resd 1                          ; +8    REENC_STATE_*
    .retired_count:     resd 1                          ; +12   active retired slots count
    .flags:             resq 1                          ; +16   REENC_FLAG_*
    .aead_vt_a:         resq 1                          ; +24   aegis_aead_vtable* (Session A)
    .aead_vt_b:         resq 1                          ; +32   aegis_aead_vtable* (Session B)
    .hash_vt:           resq 1                          ; +40   aegis_hash_vtable* (optional HKDF)
    .env_cbs:           resq 1                          ; +48   aegis_env_cbs* (optional RNG/clock)
    .user_ctx:          resq 1                          ; +56   opaque caller pointer

    .rx_key:            resb AEGIS_KEY_MATERIAL_SIZE    ; +64   Session A inbound key (128B)
    .tx_key:            resb AEGIS_KEY_MATERIAL_SIZE    ; +192  Session B outbound key (128B)

    .rx_ring:           resq 1                          ; +320  aegis_ring* inbound TLS bytes
    .stage_ring:        resq 1                          ; +328  aegis_ring* bounded staging ring
    .tx_queue:          resq 1                          ; +336  reenc_tx_queue* outbound queue
    .work_buf:          resq 1                          ; +344  scratch buffer >= REENC_TLS_MIN_WORK_CAP
    .work_cap:          resq 1                          ; +352  scratch buffer capacity
    .coalesce_buf:      resq 1                          ; +360  optional persistent coalesce buffer
    .coalesce_len:      resq 1                          ; +368  bytes currently buffered in coalesce_buf
    .coalesce_cap:      resq 1                          ; +376  capacity of coalesce_buf
    .pending_rx_len:    resq 1                          ; +384  cached pending record len (0 if none)
    .out_mask_seq:      resq 1                          ; +392  deterministic fallback mask counter

    .rx_ws:             resb REENC_WS_META_SIZE         ; +400  inbound WS frame state (64B)
    .tx_ws:             resb REENC_WS_META_SIZE         ; +464  outbound WS frame state (64B)

    .policy:            resb REENC_POLICY_CFG_SIZE      ; +528  policy & transform config (64B)
    .audit:             resb REENC_AUDIT_CFG_SIZE       ; +592  auto-rekey & audit config (64B)
    .stats:             resb REENC_STATS_SIZE           ; +656  counters & accounting (128B)

    .retired_slots:     resb (REENC_MAX_RETIRED_SLOTS * REENC_KEY_SLOT_SIZE) ; +784 (1152B)

    .last_err:          resq 1                          ; +1936 last error code recorded
    .last_err_locus:    resq 1                          ; +1944 diagnostic locus ID
    .tls_pad_len:       resd 1                          ; +1952 per-record TLS inner padding bytes
    .out_mask_seed:     resd 1                          ; +1956 seed for outbound mask generation
    .reserved_tail:     resb 24                         ; +1960 pad to 1984 bytes
endstruc
%define REENC_BRIDGE_SIZE 1984

%endif ; AEGIS_REENCRYPT_INC
