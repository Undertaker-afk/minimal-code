; ============================================================================
; src/ws_frame/ws_frame.inc — RFC 6455 WebSocket Frame Engine Definitions
; ============================================================================
; Module: ws_frame (Worker w7)
; ISA:    x86-64 + SSE2 only (Win64 / ELF64 dual-ABI via core/abi.inc)
; Deps:   core/ only (abi.inc, types.inc, errors.inc, mem.asm, ringbuf.asm)
; ============================================================================
%ifndef AEGIS_WS_FRAME_INC
%define AEGIS_WS_FRAME_INC

%include "abi.inc"
%include "types.inc"
%include "errors.inc"

; ----------------------------------------------------------------------------
; RFC 6455 Wire Bit Masks & Limits
; ----------------------------------------------------------------------------
%define WS_WIRE_FIN_BIT                 0x80
%define WS_WIRE_RSV1_BIT                0x40
%define WS_WIRE_RSV2_BIT                0x20
%define WS_WIRE_RSV3_BIT                0x10
%define WS_WIRE_RSV_MASK                0x70
%define WS_WIRE_OPCODE_MASK             0x0F

%define WS_WIRE_MASK_BIT                0x80
%define WS_WIRE_LEN7_MASK               0x7F

%define WS_LEN_EXT16_MARKER             126
%define WS_LEN_EXT64_MARKER             127
%define WS_LEN_EXT16_MIN                126
%define WS_LEN_EXT64_MIN                65536

%define WS_MIN_HDR_LEN                  2
%define WS_MAX_HDR_LEN                  14
%define WS_MASK_KEY_LEN                 4
%define WS_MAX_CTRL_PAYLOAD             125
%define WS_MAX_CLOSE_REASON             123
%define WS_DEFAULT_MAX_FRAME_LEN        (16 * 1024 * 1024)
%define WS_DEFAULT_MAX_MSG_LEN          (16 * 1024 * 1024)

; ----------------------------------------------------------------------------
; Extended RFC 6455 Close Status Codes (complementing core/types.inc)
; ----------------------------------------------------------------------------
%define WS_CLOSE_NO_STATUS              1005
%define WS_CLOSE_ABNORMAL               1006
%define WS_CLOSE_MANDATORY_EXT          1010
%define WS_CLOSE_SERVICE_RESTART        1012
%define WS_CLOSE_TRY_AGAIN_LATER        1013
%define WS_CLOSE_BAD_GATEWAY            1014
%define WS_CLOSE_TLS_HANDSHAKE          1015
%define WS_CLOSE_PRIVATE_MIN            3000
%define WS_CLOSE_PRIVATE_MAX            4999

; ----------------------------------------------------------------------------
; Endpoint Roles & Configuration Flags
; ----------------------------------------------------------------------------
%define WS_ROLE_SERVER                  0
%define WS_ROLE_CLIENT                  1

%define WS_CFG_ALLOW_RSV1               (1 << 0)  ; permessage-deflate (RFC 7692)
%define WS_CFG_REQUIRE_MASK             (1 << 1)  ; require MASK=1 on inbound
%define WS_CFG_FORBID_MASK              (1 << 2)  ; reject MASK=1 on inbound
%define WS_CFG_SKIP_UTF8                (1 << 3)  ; disable UTF-8 check on Text
%define WS_CFG_ALLOW_EMPTY_CLOSE        (1 << 4)  ; allow 0-byte Close payload (default on)
%define WS_CFG_STRICT_RSV_CONT          (1 << 5)  ; enforce RSV1=0 on Cont/Ctrl (always on)

%define WS_DEFAULT_SERVER_FLAGS         (WS_CFG_REQUIRE_MASK | WS_CFG_ALLOW_EMPTY_CLOSE | WS_CFG_STRICT_RSV_CONT)
%define WS_DEFAULT_CLIENT_FLAGS         (WS_CFG_FORBID_MASK  | WS_CFG_ALLOW_EMPTY_CLOSE | WS_CFG_STRICT_RSV_CONT)

; ----------------------------------------------------------------------------
; Header Flags (ws_frame_hdr.flags)
; ----------------------------------------------------------------------------
%define WS_HDR_F_CONTROL                (1 << 0)  ; opcode >= 0x8
%define WS_HDR_F_COMPRESSED             (1 << 1)  ; rsv1 == 1 on first data frame
%define WS_HDR_F_EXT16                  (1 << 2)  ; used 16-bit extended length
%define WS_HDR_F_EXT64                  (1 << 3)  ; used 64-bit extended length

; ----------------------------------------------------------------------------
; Streaming Receiver Wire Stages (ws_rx_state.wire_stage)
; ----------------------------------------------------------------------------
%define WS_STAGE_HDR_BASE               0         ; collecting first 2 bytes
%define WS_STAGE_HDR_REST               1         ; collecting ext len + mask key
%define WS_STAGE_PAYLOAD                2         ; collecting frame payload bytes
%define WS_STAGE_ERROR                  3         ; fatal protocol/UTF-8 error latched

; ----------------------------------------------------------------------------
; Reassembler Event Types (ws_msg_event.event_type)
; ----------------------------------------------------------------------------
%define WS_EVT_NONE                     0
%define WS_EVT_NEED_MORE                1         ; input exhausted mid-frame/msg
%define WS_EVT_DATA_MSG                 2         ; complete Text or Binary msg ready
%define WS_EVT_PING                     3         ; complete Ping frame ready
%define WS_EVT_PONG                     4         ; complete Pong frame ready
%define WS_EVT_CLOSE                    5         ; complete validated Close frame ready
%define WS_EVT_ERROR                    6         ; protocol / UTF-8 / size error

; ----------------------------------------------------------------------------
; Streaming UTF-8 DFA States (ws_utf8_dfa.state)
; ----------------------------------------------------------------------------
%define WS_UTF8_ACCEPT                  0
%define WS_UTF8_REJECT                  1
%define WS_UTF8_TAIL1                   2
%define WS_UTF8_TAIL2                   3
%define WS_UTF8_E0                      4
%define WS_UTF8_ED                      5
%define WS_UTF8_TAIL3                   6
%define WS_UTF8_F0                      7
%define WS_UTF8_F4                      8

%define WS_UTF8_F_STRICT                (1 << 0)

; ----------------------------------------------------------------------------
; TX Frame Spec Flags
; ----------------------------------------------------------------------------
%define WS_TX_F_AUTO_MASK               (1 << 0)

; ----------------------------------------------------------------------------
; Struct: ws_frame_hdr (64 bytes)
;   Decoded or encode-ready RFC 6455 frame header.
; ----------------------------------------------------------------------------
struc ws_frame_hdr
    .fin:          resb 1       ; 0 or 1
    .rsv1:         resb 1       ; 0 or 1
    .rsv2:         resb 1       ; 0 or 1 (must be 0 on wire)
    .rsv3:         resb 1       ; 0 or 1 (must be 0 on wire)
    .opcode:       resb 1       ; WS_OP_* (0x0..0xF)
    .masked:       resb 1       ; 0 or 1
    .hdr_len:      resb 1       ; total header bytes on wire (2..14)
    .flags:        resb 1       ; WS_HDR_F_*
    .mask_key:     resd 1       ; 4-byte wire-order mask key (byte 0 in LSB)
    .close_code:   resw 1       ; optional close code hint (0 if none)
    .pad0:         resw 1
    .payload_len:  resq 1       ; payload byte length [0, 2^63 - 1]
    .wire_offset:  resq 1       ; caller/stream diagnostic offset
    .reserved:     resq 4       ; pad to 64 bytes
endstruc
%define WS_FRAME_HDR_SIZE 64

; ----------------------------------------------------------------------------
; Struct: ws_utf8_dfa (32 bytes)
;   Incremental RFC 3629 UTF-8 DFA state across fragment boundaries.
; ----------------------------------------------------------------------------
struc ws_utf8_dfa
    .state:        resd 1       ; WS_UTF8_ACCEPT .. WS_UTF8_F4
    .flags:        resd 1       ; WS_UTF8_F_*
    .bytes_seen:   resq 1       ; total bytes processed in current stream
    .err_offset:   resq 1       ; byte index of first error
    .codepoint:    resd 1       ; current partial/last codepoint
    .reserved:     resd 1
endstruc
%define WS_UTF8_DFA_SIZE 32

; ----------------------------------------------------------------------------
; Struct: ws_rx_config (48 bytes)
;   Validation limits and protocol role for wire & reassembly engine.
; ----------------------------------------------------------------------------
struc ws_rx_config
    .role:           resd 1     ; WS_ROLE_SERVER / WS_ROLE_CLIENT
    .flags:          resd 1     ; WS_CFG_* bitmask
    .max_frame_len:  resq 1     ; max single frame payload (0 = default 16 MiB)
    .max_msg_len:    resq 1     ; max reassembled msg payload (0 = default 16 MiB)
    .max_ctrl_len:   resq 1     ; max control payload (0 = 125, capped at 125)
    .max_fragments:  resq 1     ; max fragments per msg (0 = unlimited)
endstruc
%define WS_RX_CONFIG_SIZE 48

; ----------------------------------------------------------------------------
; Struct: ws_rx_state (400 bytes)
;   Full streaming WebSocket receiver, fragmentation reassembler, and
;   interleaved control-frame dispatcher.
; ----------------------------------------------------------------------------
struc ws_rx_state
    .cfg:              resb WS_RX_CONFIG_SIZE   ; 48B @ 0
    .wire_stage:       resd 1                   ; WS_STAGE_* @ 48
    .hdr_have:         resb 1                   ; 0..14 @ 52
    .hdr_need:         resb 1                   ; 2..14 @ 53
    .cur_mask_phase:   resb 1                   ; 0..3 @ 54
    .msg_active:       resb 1                   ; 0/1 fragmented msg active @ 55
    .msg_opcode:       resb 1                   ; WS_OP_TEXT or WS_OP_BINARY @ 56
    .msg_rsv1:         resb 1                   ; 0/1 from first fragment @ 57
    .msg_compressed:   resb 1                   ; 0/1 skip UTF-8 on wire @ 58
    .in_ctrl:          resb 1                   ; 0/1 currently reading ctrl frame @ 59
    .ctrl_len:         resd 1                   ; bytes stored in ctrl_buf @ 60
    .cur_hdr:          resb WS_FRAME_HDR_SIZE   ; 64B @ 64
    .cur_payload_rem:  resq 1                   ; remaining payload bytes @ 128
    .msg_frag_count:   resq 1                   ; fragments in active msg @ 136
    .msg_total_len:    resq 1                   ; accumulated msg bytes @ 144
    .data_buf_ptr:     resq 1                   ; caller reassembly buffer @ 152
    .data_buf_cap:     resq 1                   ; capacity of data_buf_ptr @ 160
    .data_buf_len:     resq 1                   ; occupied bytes in data_buf_ptr @ 168
    .utf8:             resb WS_UTF8_DFA_SIZE    ; 32B @ 176
    .hdr_buf:          resb 16                  ; 14B wire header + 2B pad @ 208
    .ctrl_buf:         resb 128                 ; 125B control payload + 3B pad @ 224
    .frames_rx:        resq 1                   ; total completed frames @ 352
    .ctrl_rx:          resq 1                   ; total completed control frames @ 360
    .data_bytes_rx:    resq 1                   ; total data payload bytes @ 368
    .total_wire_rx:    resq 1                   ; total wire bytes consumed @ 376
    .last_close_code:  resw 1                   ; last valid Close status code @ 384
    .last_err_code:    resw 1                   ; suggested RFC 6455 Close code @ 386
    .last_status:      resd 1                   ; last negative aegis_status @ 388
    .reserved:         resq 1                   ; pad to 400 bytes @ 392
endstruc
%define WS_RX_STATE_SIZE 400

; ----------------------------------------------------------------------------
; Struct: ws_msg_event (64 bytes)
;   Output event populated by ws_rx_feed / ws_rx_feed_ring / ws_rx_feed_slice.
; ----------------------------------------------------------------------------
struc ws_msg_event
    .event_type:       resd 1                   ; WS_EVT_* @ 0
    .err_status:       resd 1                   ; negative error on WS_EVT_ERROR @ 4
    .opcode:           resb 1                   ; WS_OP_* @ 8
    .fin:              resb 1                   ; 0 or 1 @ 9
    .rsv1:             resb 1                   ; 0 or 1 @ 10
    .compressed:       resb 1                   ; 0 or 1 @ 11
    .close_code:       resw 1                   ; Close code or suggested error close @ 12
    .flags:            resw 1                   ; event flags @ 14
    .payload_ptr:      resq 1                   ; pointer to reassembled/ctrl payload @ 16
    .payload_len:      resq 1                   ; byte length of payload @ 24
    .reason_ptr:       resq 1                   ; Close reason UTF-8 pointer @ 32
    .reason_len:       resq 1                   ; Close reason length @ 40
    .frag_count:       resq 1                   ; fragment count for data msg @ 48
    .wire_bytes:       resq 1                   ; wire bytes consumed for event @ 56
endstruc
%define WS_MSG_EVENT_SIZE 64

; ----------------------------------------------------------------------------
; Struct: ws_tx_frame_spec (48 bytes)
;   Specification for encoding outbound frames or streaming frame writes.
; ----------------------------------------------------------------------------
struc ws_tx_frame_spec
    .payload_ptr:      resq 1                   ; @ 0
    .payload_len:      resq 1                   ; @ 8
    .opcode:           resb 1                   ; @ 16
    .fin:              resb 1                   ; @ 17
    .rsv1:             resb 1                   ; @ 18
    .masked:           resb 1                   ; @ 19
    .mask_key:         resd 1                   ; @ 20
    .phase_offset:     resb 1                   ; @ 24
    .flags:            resb 1                   ; @ 25
    .pad0:             resw 1                   ; @ 26
    .close_code:       resw 1                   ; @ 28
    .pad1:             resw 1                   ; @ 30
    .reserved:         resq 2                   ; @ 32..48
endstruc
%define WS_TX_FRAME_SPEC_SIZE 48

; ----------------------------------------------------------------------------
; Struct: ws_stream_tx (64 bytes)
;   Incremental outbound WebSocket frame serializer.
; ----------------------------------------------------------------------------
struc ws_stream_tx
    .hdr_buf:          resb 16                  ; @ 0
    .hdr_len:          resq 1                   ; @ 16
    .hdr_sent:         resq 1                   ; @ 24
    .payload_ptr:      resq 1                   ; @ 32
    .payload_len:      resq 1                   ; @ 40
    .payload_sent:     resq 1                   ; @ 48
    .mask_key:         resd 1                   ; @ 56
    .masked:           resb 1                   ; @ 60
    .mask_phase:       resb 1                   ; @ 61
    .done:             resb 1                   ; @ 62
    .pad0:             resb 1                   ; @ 63
endstruc
%define WS_STREAM_TX_SIZE 64

; ----------------------------------------------------------------------------
; Struct: ws_frame_stats (64 bytes)
;   Snapshot of receiver counters and diagnostic state.
; ----------------------------------------------------------------------------
struc ws_frame_stats
    .frames_rx:        resq 1
    .ctrl_rx:          resq 1
    .data_bytes_rx:    resq 1
    .total_wire_rx:    resq 1
    .msg_frag_count:   resq 1
    .msg_total_len:    resq 1
    .last_close_code:  resw 1
    .last_err_code:    resw 1
    .last_status:      resd 1
    .reserved:         resq 1
endstruc
%define WS_FRAME_STATS_SIZE 64

%endif ; AEGIS_WS_FRAME_INC
