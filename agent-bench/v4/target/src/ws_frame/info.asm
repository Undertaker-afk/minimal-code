; ============================================================================
; src/ws_frame/info.asm — Module Metadata, Config Helpers & Opcode Tables
; ============================================================================
; Module: ws_frame (Worker w7)
; Spec:   RFC 6455 (WebSocket Protocol) + RFC 7692 RSV1 negotiation support
;
; File Map:
;   ws_frame.inc — Structs, constants, wire masks, DFA & state machine enums
;   info.asm     — Module descriptor, default configs, opcode & close mapping
;   ws_wire.asm  — 2..14 byte header decoder/encoder, canonical & MSB checks
;   ws_mask.asm  — SSE2 pxor + qword + scalar XOR masking w/ phase_offset
;   ws_utf8.asm  — Streaming DFA UTF-8 validator (with SSE2 ASCII fast-path)
;                  + RFC 6455 §7.4.1 Close code & reason validation
;   ws_reasm.asm — Streaming fragmentation reassembler + interleaved ctrl frames
;   ws_tx.asm    — Outbound frame builder, incremental TX writer, Pong/Close
;   ws_ring.asm  — Ring buffer (aegis_ring) & slice (aegis_slice) adapters
;
; Public Symbols (all SysV internal ABI: rdi, rsi, rdx, rcx, r8, r9 -> rax):
;   info.asm:
;     ws_frame_component_info, ws_frame_version_string,
;     ws_frame_default_config, ws_frame_status_to_close_code,
;     ws_frame_opcode_name, ws_frame_is_control_opcode,
;     ws_frame_is_data_opcode, ws_frame_is_valid_opcode
;   ws_wire.asm:
;     ws_wire_peek_hdr_needed, ws_wire_validate_hdr, ws_wire_decode_hdr,
;     ws_wire_hdr_size, ws_wire_encode_hdr, ws_wire_encode_frame,
;     ws_wire_encode_ctrl
;   ws_mask.asm:
;     ws_xor_mask, ws_xor_mask_copy, ws_xor_mask_from_bytes
;   ws_utf8.asm:
;     ws_utf8_init, ws_utf8_reset, ws_utf8_feed, ws_utf8_finish,
;     ws_utf8_validate_buf, ws_close_validate_code, ws_close_validate_payload
;   ws_reasm.asm:
;     ws_rx_init, ws_rx_reset, ws_rx_set_config, ws_rx_feed,
;     ws_rx_has_active_msg, ws_rx_active_msg_len, ws_rx_get_stats
;   ws_tx.asm:
;     ws_tx_init, ws_tx_write_chunk, ws_tx_build_pong_from_ping,
;     ws_tx_build_close_frame, ws_tx_build_frame_to_ring, ws_tx_frag_plan
;   ws_ring.asm:
;     ws_rx_feed_ring, ws_rx_feed_slice, ws_wire_decode_ring_hdr
;
; ABI & Register Contract:
;   - All functions obey canonical System V AMD64 arguments (rdi..r9) and
;     preserve rbx, rbp, r12..r15 across calls via FN_PROLOGUE / FN_EPILOGUE.
;   - SSE2 routines use only volatile xmm0..xmm5 (never clobbering xmm6..xmm15).
;   - All memory accesses in .text/.rodata/.bss use RIP-relative addressing
;     (`default rel`).
; ============================================================================
default rel

%include "ws_frame.inc"

extern aegis_memset

section .rodata
_ws_mod_name:        db "ws_frame", 0
_ws_mod_ver:         db "4.0.0-aegisws-rfc6455", 0

_ws_op_cont_str:     db "CONTINUATION", 0
_ws_op_text_str:     db "TEXT", 0
_ws_op_bin_str:      db "BINARY", 0
_ws_op_close_str:    db "CLOSE", 0
_ws_op_ping_str:     db "PING", 0
_ws_op_pong_str:     db "PONG", 0
_ws_op_rsv_str:      db "RESERVED", 0

; Opcode validity lookup table (16 entries):
;   0 = invalid, 1 = data opcode, 2 = control opcode
_ws_opcode_class_tbl:
    db 1, 1, 1, 0, 0, 0, 0, 0   ; 0x0..0x7
    db 2, 2, 2, 0, 0, 0, 0, 0   ; 0x8..0xF

section .bss
    alignb 16
_ws_comp_info: resb AEGIS_COMPONENT_INFO_SIZE

section .text
global ws_frame_component_info
global ws_frame_version_string
global ws_frame_default_config
global ws_frame_status_to_close_code
global ws_frame_opcode_name
global ws_frame_is_control_opcode
global ws_frame_is_data_opcode
global ws_frame_is_valid_opcode

; ----------------------------------------------------------------------------
; ws_frame_component_info() -> rax = const aegis_component_info*
; Purpose:   Returns pointer to static module registration descriptor.
; Inputs:    None.
; Return:    rax = pointer to aegis_component_info (32 bytes).
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_component_info:
    lea rax, [rel _ws_comp_info]
    cmp qword [rax + aegis_component_info.name_ptr], 0
    jne .ready
    lea rcx, [rel _ws_mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _ws_mod_ver]
    mov [rax + aegis_component_info.version_ptr], rcx
    mov qword [rax + aegis_component_info.loc_hint], 3600
    mov qword [rax + aegis_component_info.flags], 0x00000001
.ready:
    ret

; ----------------------------------------------------------------------------
; ws_frame_version_string() -> rax = const char*
; Purpose:   Returns NUL-terminated version string for ws_frame.
; Inputs:    None.
; Return:    rax = pointer to static version C-string.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_version_string:
    lea rax, [rel _ws_mod_ver]
    ret

; ----------------------------------------------------------------------------
; ws_frame_default_config(rdi=ws_rx_config*, rsi=role) -> rax = status
; Purpose:   Populates a ws_rx_config struct with safe RFC 6455 defaults.
; Inputs:    rdi = pointer to ws_rx_config (48 bytes)
;            rsi = WS_ROLE_SERVER (0) or WS_ROLE_CLIENT (1)
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0 (16-byte aligned).
; ----------------------------------------------------------------------------
ws_frame_default_config:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp rsi, WS_ROLE_CLIENT
    ja .inval

    mov r12, rdi
    mov r13, rsi

    ; Zero the struct cleanly first
    xor rsi, rsi
    mov rdx, WS_RX_CONFIG_SIZE
    call aegis_memset

    mov [r12 + ws_rx_config.role], r13d
    cmp r13d, WS_ROLE_SERVER
    jne .client_flags
    mov dword [r12 + ws_rx_config.flags], WS_DEFAULT_SERVER_FLAGS
    jmp .set_limits
.client_flags:
    mov dword [r12 + ws_rx_config.flags], WS_DEFAULT_CLIENT_FLAGS

.set_limits:
    mov rax, WS_DEFAULT_MAX_FRAME_LEN
    mov [r12 + ws_rx_config.max_frame_len], rax
    mov [r12 + ws_rx_config.max_msg_len], rax
    mov qword [r12 + ws_rx_config.max_ctrl_len], WS_MAX_CTRL_PAYLOAD
    mov qword [r12 + ws_rx_config.max_fragments], 0

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_frame_status_to_close_code(rdi=aegis_status) -> rax = close_code (u16)
; Purpose:   Maps an internal AegisWS error code to the canonical RFC 6455
;            WebSocket Close status code to transmit to peer.
; Inputs:    rdi = signed 64-bit aegis_status.
; Return:    rax = RFC 6455 close code (1000..1011).
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_status_to_close_code:
    cmp rdi, AEGIS_OK
    je .normal
    cmp rdi, AEGIS_ERR_CLOSED
    je .normal
    cmp rdi, AEGIS_ERR_UTF8
    je .utf8
    cmp rdi, AEGIS_ERR_TOO_LARGE
    je .too_big
    cmp rdi, AEGIS_ERR_OVERFLOW
    je .too_big
    cmp rdi, AEGIS_ERR_NOMEM
    je .too_big
    cmp rdi, AEGIS_ERR_UNSUPPORTED
    je .unsupported
    cmp rdi, AEGIS_ERR_RATELIMIT
    je .policy
    cmp rdi, AEGIS_ERR_AUTH
    je .policy
.protocol:
    mov eax, WS_CLOSE_PROTOCOL_ERR
    ret
.normal:
    mov eax, WS_CLOSE_NORMAL
    ret
.utf8:
    mov eax, WS_CLOSE_INVALID_UTF8
    ret
.too_big:
    mov eax, WS_CLOSE_MSG_TOO_BIG
    ret
.unsupported:
    mov eax, WS_CLOSE_UNSUPPORTED_DATA
    ret
.policy:
    mov eax, WS_CLOSE_POLICY_VIOLATION
    ret

; ----------------------------------------------------------------------------
; ws_frame_opcode_name(rdi=opcode) -> rax = const char*
; Purpose:   Returns human-readable C-string for an RFC 6455 4-bit opcode.
; Inputs:    rdi = opcode (0..15; upper bits masked/checked).
; Return:    rax = pointer to static NUL-terminated string.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_opcode_name:
    cmp rdi, WS_OP_CONT
    je .cont
    cmp rdi, WS_OP_TEXT
    je .text
    cmp rdi, WS_OP_BINARY
    je .bin
    cmp rdi, WS_OP_CLOSE
    je .close
    cmp rdi, WS_OP_PING
    je .ping
    cmp rdi, WS_OP_PONG
    je .pong
    lea rax, [rel _ws_op_rsv_str]
    ret
.cont:
    lea rax, [rel _ws_op_cont_str]
    ret
.text:
    lea rax, [rel _ws_op_text_str]
    ret
.bin:
    lea rax, [rel _ws_op_bin_str]
    ret
.close:
    lea rax, [rel _ws_op_close_str]
    ret
.ping:
    lea rax, [rel _ws_op_ping_str]
    ret
.pong:
    lea rax, [rel _ws_op_pong_str]
    ret

; ----------------------------------------------------------------------------
; ws_frame_is_control_opcode(rdi=opcode) -> rax = 1 if control else 0
; Purpose:   Checks if opcode is a valid RFC 6455 control opcode (0x8..0xA).
; Inputs:    rdi = opcode.
; Return:    rax = 1 if 0x8, 0x9, or 0xA; else 0.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_is_control_opcode:
    xor eax, eax
    cmp rdi, 15
    ja .done
    lea rcx, [rel _ws_opcode_class_tbl]
    cmp byte [rcx + rdi], 2
    sete al
.done:
    ret

; ----------------------------------------------------------------------------
; ws_frame_is_data_opcode(rdi=opcode) -> rax = 1 if data else 0
; Purpose:   Checks if opcode is a valid RFC 6455 data opcode (0x0..0x2).
; Inputs:    rdi = opcode.
; Return:    rax = 1 if 0x0, 0x1, or 0x2; else 0.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_is_data_opcode:
    xor eax, eax
    cmp rdi, 15
    ja .done
    lea rcx, [rel _ws_opcode_class_tbl]
    cmp byte [rcx + rdi], 1
    sete al
.done:
    ret

; ----------------------------------------------------------------------------
; ws_frame_is_valid_opcode(rdi=opcode) -> rax = 1 if valid else 0
; Purpose:   Checks if opcode is defined by RFC 6455 (0x0..0x2 or 0x8..0xA).
; Inputs:    rdi = opcode.
; Return:    rax = 1 if valid RFC 6455 opcode, else 0.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_frame_is_valid_opcode:
    xor eax, eax
    cmp rdi, 15
    ja .done
    lea rcx, [rel _ws_opcode_class_tbl]
    cmp byte [rcx + rdi], 0
    setne al
.done:
    ret
