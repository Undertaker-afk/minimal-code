; ============================================================================
; tls_record/tls_record.inc — TLS 1.3 Record Layer Contracts & Structs
; ============================================================================
; RFC 8446 Section 5 (Record Protocol) + Section 6 (Alert Protocol) +
; Section 7.2 (KeyUpdate) definitions for AegisWS (pure x86-64 + SSE2 NASM).
;
; Dependencies:
;   - core/abi.inc
;   - core/types.inc
;   - core/errors.inc
;   - core/vtable.inc
; ============================================================================
%ifndef AEGIS_TLS_RECORD_INC
%define AEGIS_TLS_RECORD_INC

%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; TLS Protocol Versions (host byte order)
; ----------------------------------------------------------------------------
%define TLS_VER_SSL30                   0x0300
%define TLS_VER_TLS10                   0x0301
%define TLS_VER_TLS11                   0x0302
%define TLS_VER_TLS12                   0x0303
%define TLS_VER_TLS13                   0x0304

; ----------------------------------------------------------------------------
; TLS 1.3 Record Layer Limits (RFC 8446 §5.1 - §5.4)
; ----------------------------------------------------------------------------
%define TLS_REC_HDR_BYTES               5
%define TLS_REC_MAX_PLAINTEXT           16384       ; 2^14 bytes
%define TLS_REC_MAX_EXPANSION           256         ; inner CT(1) + pad + tag
%define TLS_REC_MAX_CIPHERTEXT          16640       ; 2^14 + 256 bytes
%define TLS_REC_MAX_INNER_PT            16624       ; 16640 - 16B AEAD tag
%define TLS_REC_MIN_CIPHERTEXT          17          ; 1B inner CT + 16B tag
%define TLS_REC_ALERT_LEN               2           ; level(1) + description(1)
%define TLS_REC_CCS_LEN                 1           ; single 0x01 byte
%define TLS_REC_CCS_BYTE                0x01
%define TLS_REC_DEFAULT_MAX_CCS         32          ; anti-flood bound
%define TLS_REC_SECRET_LEN              32          ; SHA-256 secret size
%define TLS_REC_NONCE_LEN               12          ; RFC 8446 §5.3 nonce
%define TLS_REC_TAG_LEN                 16          ; AEAD tag size

; ----------------------------------------------------------------------------
; Directions & Epoch Constants
; ----------------------------------------------------------------------------
%define TLS_DIR_RX                      0
%define TLS_DIR_TX                      1

%define TLS_EPOCH_PLAINTEXT             0
%define TLS_EPOCH_HANDSHAKE             1
%define TLS_EPOCH_APPLICATION           2

; ----------------------------------------------------------------------------
; Key Material Flags (aegis_key_material.flags)
; ----------------------------------------------------------------------------
%define TLS_KEY_F_ACTIVE                0x00000001
%define TLS_KEY_F_NEEDS_REKEY           0x00000002
%define TLS_KEY_F_KEY_PHASE_1           0x00000004
%define TLS_KEY_F_EXHAUSTED             0x00000008

; ----------------------------------------------------------------------------
; Header Flags (tls_record_hdr.flags)
; ----------------------------------------------------------------------------
%define TLS_HDR_F_VALID                 0x01
%define TLS_HDR_F_CCS                   0x02
%define TLS_HDR_F_TLS10_LEGACY          0x04
%define TLS_HDR_F_ENCRYPTED             0x08

; ----------------------------------------------------------------------------
; Context Flags (tls_record_ctx.flags)
; ----------------------------------------------------------------------------
%define TLS_CTX_F_INITIALIZED           0x00000001
%define TLS_CTX_F_ALLOW_CCS             0x00000002
%define TLS_CTX_F_ALLOW_PLAIN_ALERT     0x00000004
%define TLS_CTX_F_IS_SERVER             0x00000008
%define TLS_CTX_F_STRICT_LEGACY_VER     0x00000010
%define TLS_CTX_F_CLOSED_RX             0x00000020
%define TLS_CTX_F_CLOSED_TX             0x00000040
%define TLS_CTX_F_FATAL_ERR             0x00000080

; ----------------------------------------------------------------------------
; Padding Policies (tls_record_ctx.pad_policy)
; ----------------------------------------------------------------------------
%define TLS_PAD_NONE                    0
%define TLS_PAD_FIXED                   1
%define TLS_PAD_BLOCK_ALIGN             2
%define TLS_PAD_JITTER                  3

; ----------------------------------------------------------------------------
; Stream Accumulator States (tls_stream_acc.state)
; ----------------------------------------------------------------------------
%define TLS_ACC_NEED_HDR                0
%define TLS_ACC_NEED_BODY               1
%define TLS_ACC_READY                   2
%define TLS_ACC_ERROR                   3

; ----------------------------------------------------------------------------
; TLS 1.3 Alert Levels & Descriptions (RFC 8446 §6)
; ----------------------------------------------------------------------------
%define TLS_ALERT_LEVEL_WARNING         1
%define TLS_ALERT_LEVEL_FATAL           2

%define TLS_ALERT_CLOSE_NOTIFY                  0
%define TLS_ALERT_UNEXPECTED_MESSAGE            10
%define TLS_ALERT_BAD_RECORD_MAC                20
%define TLS_ALERT_RECORD_OVERFLOW               22
%define TLS_ALERT_HANDSHAKE_FAILURE             40
%define TLS_ALERT_BAD_CERTIFICATE               42
%define TLS_ALERT_UNSUPPORTED_CERTIFICATE       43
%define TLS_ALERT_CERTIFICATE_REVOKED           44
%define TLS_ALERT_CERTIFICATE_EXPIRED           45
%define TLS_ALERT_CERTIFICATE_UNKNOWN           46
%define TLS_ALERT_ILLEGAL_PARAMETER             47
%define TLS_ALERT_UNKNOWN_CA                    48
%define TLS_ALERT_ACCESS_DENIED                 49
%define TLS_ALERT_DECODE_ERROR                  50
%define TLS_ALERT_DECRYPT_ERROR                 51
%define TLS_ALERT_PROTOCOL_VERSION              70
%define TLS_ALERT_INSUFFICIENT_SECURITY         71
%define TLS_ALERT_INTERNAL_ERROR                80
%define TLS_ALERT_INAPPROPRIATE_FALLBACK        86
%define TLS_ALERT_USER_CANCELED                 90
%define TLS_ALERT_MISSING_EXTENSION             109
%define TLS_ALERT_UNSUPPORTED_EXTENSION         110
%define TLS_ALERT_UNRECOGNIZED_NAME             112
%define TLS_ALERT_BAD_CERTIFICATE_STATUS_RESP   113
%define TLS_ALERT_UNKNOWN_PSK_IDENTITY          115
%define TLS_ALERT_CERTIFICATE_REQUIRED          116
%define TLS_ALERT_NO_APPLICATION_PROTOCOL       120

; ----------------------------------------------------------------------------
; KeyUpdate Request Enum (RFC 8446 §4.6.3)
; ----------------------------------------------------------------------------
%define TLS_KEY_UPDATE_NOT_REQUESTED    0
%define TLS_KEY_UPDATE_REQUESTED        1

; ----------------------------------------------------------------------------
; Special Positive Return Hint Codes (for auxiliary helpers)
; ----------------------------------------------------------------------------
%define TLS_REC_CCS_SKIPPED             1

; ============================================================================
; Struct Definitions
; ============================================================================

; ----------------------------------------------------------------------------
; tls_record_hdr (16 bytes)
;   Decoded 5-byte TLS record header + raw AAD bytes.
; ----------------------------------------------------------------------------
struc tls_record_hdr
    .content_type:  resb 1      ; 0: outer ContentType (20..23)
    .pad0:          resb 1      ; 1: reserved 0
    .legacy_ver:    resw 1      ; 2: host-order u16 (0x0303 / 0x0301)
    .length:        resw 1      ; 4: host-order u16 record fragment length
    .wire_bytes:    resb 5      ; 6: raw 5-byte wire header (AAD)
    .flags:         resb 1      ; 11: TLS_HDR_F_*
    .reserved:      resd 1      ; 12: alignment pad
endstruc
%define TLS_RECORD_HDR_SIZE 16

; ----------------------------------------------------------------------------
; tls_epoch_state (384 bytes)
;   Directional key material + traffic secret + epoch & key-phase tracking.
; ----------------------------------------------------------------------------
struc tls_epoch_state
    .active:            resb AEGIS_KEY_MATERIAL_SIZE    ; 0..128
    .pending:           resb AEGIS_KEY_MATERIAL_SIZE    ; 128..256
    .traffic_secret:    resb TLS_REC_SECRET_LEN         ; 256..288
    .pending_secret:    resb TLS_REC_SECRET_LEN         ; 288..320
    .key_phase:         resd 1                          ; 320..324 (0 or 1)
    .pending_valid:     resd 1                          ; 324..328
    .rekey_pending:     resd 1                          ; 328..332
    .flags:             resd 1                          ; 332..336
    .soft_seq_limit:    resq 1                          ; 336..344
    .total_records:     resq 1                          ; 344..352
    .total_bytes:       resq 1                          ; 352..360
    .rotations:         resq 1                          ; 360..368
    .reserved:          resb 16                         ; 368..384
endstruc
%define TLS_EPOCH_STATE_SIZE 384

; ----------------------------------------------------------------------------
; tls_record_stats (64 bytes)
; ----------------------------------------------------------------------------
struc tls_record_stats
    .rx_records:        resq 1  ; 0
    .tx_records:        resq 1  ; 8
    .rx_bytes:          resq 1  ; 16
    .tx_bytes:          resq 1  ; 24
    .ccs_skipped:       resq 1  ; 32
    .bad_mac_cnt:       resq 1  ; 40
    .overflow_cnt:      resq 1  ; 48
    .alerts_sent:       resq 1  ; 56
endstruc
%define TLS_RECORD_STATS_SIZE 64

; ----------------------------------------------------------------------------
; tls_record_meta (32 bytes)
;   Metadata output populated by tls_record_open / tls_record_stream_next.
; ----------------------------------------------------------------------------
struc tls_record_meta
    .content_type:      resb 1  ; 0: real inner ContentType (or epoch 0 type)
    .outer_type:        resb 1  ; 1: outer wire ContentType
    .alert_level:       resb 1  ; 2: parsed alert level (if alert)
    .alert_desc:        resb 1  ; 3: parsed alert description (if alert)
    .epoch:             resd 1  ; 4: epoch used for record
    .seq:               resq 1  ; 8: sequence number used
    .payload_len:       resq 1  ; 16: extracted plaintext length
    .pad_len:           resq 1  ; 24: trailing zeros stripped
endstruc
%define TLS_RECORD_META_SIZE 32

; ----------------------------------------------------------------------------
; tls_stream_acc (32 bytes)
;   Incremental ring-buffer frame accumulator state.
; ----------------------------------------------------------------------------
struc tls_stream_acc
    .state:             resd 1                  ; 0: TLS_ACC_*
    .ccs_streak:        resd 1                  ; 4: consecutive CCS count
    .pending_hdr:       resb TLS_RECORD_HDR_SIZE; 8..24
    .bytes_needed:      resq 1                  ; 24..32
endstruc
%define TLS_STREAM_ACC_SIZE 32

; ----------------------------------------------------------------------------
; tls_record_ctx (34208 bytes)
;   Full bidirectional TLS 1.3 record-layer state and scratch workspace.
; ----------------------------------------------------------------------------
struc tls_record_ctx
    .aead_vtbl:         resq 1                  ; 0: aegis_aead_vtable*
    .hash_vtbl:         resq 1                  ; 8: aegis_hash_vtable*
    .env_cbs:           resq 1                  ; 16: aegis_env_cbs* (optional)
    .flags:             resq 1                  ; 24: TLS_CTX_F_*
    .pad_policy:        resd 1                  ; 32: TLS_PAD_*
    .pad_param:         resd 1                  ; 36: fixed/align/max_jitter
    .max_ccs:           resd 1                  ; 40: max CCS streak
    .last_alert_level:  resb 1                  ; 44
    .last_alert_desc:   resb 1                  ; 45
    .pad0:              resw 1                  ; 46
    .last_error:        resq 1                  ; 48
    .rx:                resb TLS_EPOCH_STATE_SIZE ; 56..440
    .tx:                resb TLS_EPOCH_STATE_SIZE ; 440..824
    .rx_acc:            resb TLS_STREAM_ACC_SIZE  ; 824..856
    .stats:             resb TLS_RECORD_STATS_SIZE; 856..920
    .scratch_tx:        resb TLS_REC_MAX_CIPHERTEXT ; 920..17560
    .scratch_rx:        resb TLS_REC_MAX_CIPHERTEXT ; 17560..34200
    .scratch_pad:       resq 1                  ; 34200..34208 (16B align)
endstruc
%define TLS_RECORD_CTX_SIZE 34208

%endif
