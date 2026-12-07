; ============================================================================
; core/types.inc — Shared AegisWS ABI structs & constants (READ-ONLY)
; ============================================================================
%ifndef AEGIS_CORE_TYPES_INC
%define AEGIS_CORE_TYPES_INC

; Cipher IDs
%define AEGIS_CIPHER_NONE               0
%define AEGIS_CIPHER_CHACHA20_POLY1305  1
%define AEGIS_CIPHER_AES_128_GCM        2

; TLS 1.3 ContentTypes
%define TLS_CT_INVALID                  0
%define TLS_CT_CHANGE_CIPHER_SPEC       20
%define TLS_CT_ALERT                    21
%define TLS_CT_HANDSHAKE                22
%define TLS_CT_APPLICATION_DATA         23

; TLS 1.3 Constants
%define TLS_MAX_PLAINTEXT               16384
%define TLS_MAX_CIPHERTEXT              (16384 + 256)
%define TLS_RECORD_HDR_LEN              5
%define TLS_AEAD_TAG_LEN                16
%define TLS_KEY_MAX_LEN                 32
%define TLS_IV_LEN                      12

; WebSocket Opcodes (RFC 6455)
%define WS_OP_CONT                      0x0
%define WS_OP_TEXT                      0x1
%define WS_OP_BINARY                    0x2
%define WS_OP_CLOSE                     0x8
%define WS_OP_PING                      0x9
%define WS_OP_PONG                      0xA

; WebSocket Close Codes
%define WS_CLOSE_NORMAL                 1000
%define WS_CLOSE_GOING_AWAY             1001
%define WS_CLOSE_PROTOCOL_ERR           1002
%define WS_CLOSE_UNSUPPORTED_DATA       1003
%define WS_CLOSE_INVALID_UTF8           1007
%define WS_CLOSE_POLICY_VIOLATION       1008
%define WS_CLOSE_MSG_TOO_BIG            1009
%define WS_CLOSE_INTERNAL_ERR           1011

; ----------------------------------------------------------------------------
; aegis_slice (16 bytes)
; ----------------------------------------------------------------------------
struc aegis_slice
    .ptr: resq 1
    .len: resq 1
endstruc
%define AEGIS_SLICE_SIZE 16

; ----------------------------------------------------------------------------
; aegis_buf (32 bytes)
; ----------------------------------------------------------------------------
struc aegis_buf
    .ptr:   resq 1
    .len:   resq 1
    .cap:   resq 1
    .flags: resq 1
endstruc
%define AEGIS_BUF_SIZE 32

; ----------------------------------------------------------------------------
; aegis_ring (48 bytes) — power-of-two circular byte buffer
; ----------------------------------------------------------------------------
struc aegis_ring
    .base:       resq 1
    .cap:        resq 1     ; must be power of 2
    .head:       resq 1     ; read offset [0, cap)
    .tail:       resq 1     ; write offset [0, cap)
    .count:      resq 1     ; occupied bytes [0, cap]
    .high_water: resq 1     ; backpressure threshold
endstruc
%define AEGIS_RING_SIZE 48

; ----------------------------------------------------------------------------
; aegis_arena (32 bytes) — monotonic page-backed arena
; ----------------------------------------------------------------------------
struc aegis_arena
    .base:   resq 1
    .cap:    resq 1
    .offset: resq 1
    .flags:  resq 1
endstruc
%define AEGIS_ARENA_SIZE 32

; ----------------------------------------------------------------------------
; aegis_key_material (128 bytes)
; ----------------------------------------------------------------------------
struc aegis_key_material
    .cipher_id:  resd 1
    .epoch:      resd 1
    .key:        resb 32
    .iv:         resb 12
    .flags:      resd 1
    .seq:        resq 1
    .seq_limit:  resq 1
    .bytes_used: resq 1
    .reserved:   resb 48
endstruc
%define AEGIS_KEY_MATERIAL_SIZE 128

; ----------------------------------------------------------------------------
; aegis_component_info (32 bytes)
; ----------------------------------------------------------------------------
struc aegis_component_info
    .name_ptr:    resq 1
    .version_ptr: resq 1
    .loc_hint:    resq 1
    .flags:       resq 1
endstruc
%define AEGIS_COMPONENT_INFO_SIZE 32

%endif
