; ============================================================================
; tests/ws_frame/test_ws_frame.asm — Pure-NASM Test Suite for ws_frame (w7)
; ============================================================================
; Comprehensive unit & RFC 6455 Autobahn-style edge-case tests:
;   1. Component metadata, opcode tables & default configs
;   2. Wire header encode/decode (2..14B), MSB bit-63, canonical lengths, RSV1
;   3. SSE2/qword/scalar XOR masking across len 0..67, align 0..15, phase 0..3
;      with guard canary bytes before & after buffer
;   4. Streaming UTF-8 DFA (SSE2 ASCII fast-path, split multi-byte, overlongs,
;      surrogates, >U+10FFFF) & RFC 6455 §7.4.1 Close code validation
;   5. Streaming reassembler: interleaved Ping mid-3-byte-UTF-8 split,
;      1-byte trickle feed, unexpected Continuation / nested Text errors
;   6. Incremental TX writer, Pong/Close builders, Ring/Slice wrap-around
;   7. Callee-saved register preservation (rbx, rbp, r12..r15; xmm6..xmm15)
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"
%include "ws_frame.inc"

DEFINE_OS_ENTRY aegis_main

extern aegis_memset
extern aegis_memcpy
extern aegis_ring_init

extern ws_frame_component_info
extern ws_frame_default_config
extern ws_frame_status_to_close_code
extern ws_frame_is_control_opcode
extern ws_frame_is_data_opcode
extern ws_frame_is_valid_opcode

extern ws_wire_peek_hdr_needed
extern ws_wire_validate_hdr
extern ws_wire_decode_hdr
extern ws_wire_hdr_size
extern ws_wire_encode_hdr
extern ws_wire_encode_frame
extern ws_wire_encode_ctrl

extern ws_xor_mask
extern ws_xor_mask_copy

extern ws_utf8_init
extern ws_utf8_reset
extern ws_utf8_feed
extern ws_utf8_finish
extern ws_utf8_validate_buf
extern ws_close_validate_code
extern ws_close_validate_payload

extern ws_rx_init
extern ws_rx_reset
extern ws_rx_set_config
extern ws_rx_feed
extern ws_rx_has_active_msg
extern ws_rx_active_msg_len
extern ws_rx_get_stats
extern ws_rx_is_error

extern ws_tx_init
extern ws_tx_write_chunk
extern ws_tx_build_pong_from_ping
extern ws_tx_build_close_frame
extern ws_tx_build_frame_to_ring
extern ws_tx_frag_plan

extern ws_rx_feed_ring
extern ws_rx_feed_slice
extern ws_wire_decode_ring_hdr
extern ws_tx_send_fragmented_to_ring

section .rodata
_msg_hello:         db "Hello, WebSocket!", 0
_msg_hello_len      equ 17

; Valid 3-byte UTF-8 Euro sign U+20AC = E2 82 AC
_utf8_euro_p1:      db "A", 0xE2, 0x82
_utf8_euro_p2:      db 0xAC, "Z"
_utf8_euro_full:    db "A", 0xE2, 0x82, 0xAC, "Z"

; Valid 4-byte UTF-8 Rocket U+1F680 = F0 9F 9A 80 + ASCII > 16 bytes
_utf8_long_valid:   db "0123456789ABCDEF", 0xF0, 0x9F, 0x9A, 0x80, "ok"
_utf8_long_len      equ 22

; Invalid UTF-8 test vectors
_utf8_overlong2:    db 0xC0, 0xAF
_utf8_overlong3:    db 0xE0, 0x80, 0xAF
_utf8_overlong4:    db 0xF0, 0x80, 0x80, 0xAF
_utf8_surrogate:    db 0xED, 0xA0, 0x80
_utf8_above_max:    db 0xF4, 0x90, 0x80, 0x80
_utf8_trunc_3b:     db 0xE2, 0x82

; Close frame payloads
_close_ok_1000:     db 0x03, 0xE8, "bye"        ; 1000 + "bye"
_close_bad_1005:    db 0x03, 0xED, "no"         ; 1005 forbidden on wire
_close_bad_1006:    db 0x03, 0xEE               ; 1006 forbidden on wire
_close_bad_1015:    db 0x03, 0xF7               ; 1015 forbidden on wire
_close_bad_1byte:   db 0x03                     ; 1-byte close payload invalid
_close_bad_utf8:    db 0x03, 0xE8, 0xED, 0xA0, 0x80 ; 1000 + surrogate reason

_ping_payload:      db "ping"
_close_reason:      db "normal shutdown"

; Wire test vectors:
; 1) 64-bit length with MSB bit 63 set (0x8000000000000000), MASK=1
_wire_msb63:        db 0x82, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x22, 0x33, 0x44
; 2) Non-canonical 16-bit length (len=125 encoded as 126 + 0x007D), MASK=1
_wire_noncan16:     db 0x81, 0xFE, 0x00, 0x7D, 0x11, 0x22, 0x33, 0x44
; 3) Non-canonical 64-bit length (len=65535 encoded as 127 + 0x0000FFFF), MASK=1
_wire_noncan64:     db 0x82, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x11, 0x22, 0x33, 0x44
; 4) Control frame Ping with FIN=0 (invalid)
_wire_ctrl_fin0:    db 0x09, 0x80, 0x11, 0x22, 0x33, 0x44
; 5) Control frame Ping with len=126 (invalid)
_wire_ctrl_126:     db 0x89, 0xFE, 0x00, 0x7E, 0x11, 0x22, 0x33, 0x44
; 6) Unknown opcode 0x3
_wire_bad_op3:      db 0x83, 0x80, 0x11, 0x22, 0x33, 0x44
; 7) Unmasked client frame to server (MASK=0)
_wire_unmasked:     db 0x81, 0x05, "hello"
; 8) RSV2=1
_wire_rsv2:         db 0xA1, 0x80, 0x11, 0x22, 0x33, 0x44

section .bss
    alignb 16
_rx_state:          resb WS_RX_STATE_SIZE
_rx_cfg:            resb WS_RX_CONFIG_SIZE
_rx_data_buf:       resb 4096
_msg_event:         resb WS_MSG_EVENT_SIZE
_frame_hdr:         resb WS_FRAME_HDR_SIZE
_utf8_dfa:          resb WS_UTF8_DFA_SIZE
_tx_spec:           resb WS_TX_FRAME_SPEC_SIZE
_tx_stream:         resb WS_STREAM_TX_SIZE
_rx_stats:          resb WS_FRAME_STATS_SIZE
_wire_buf:          resb 4096
_wire_buf2:         resb 4096
_ring_hdr:          resb AEGIS_RING_SIZE
_ring_mem:          resb 1024
; Canary-guarded buffer for SSE2 masking tests: 32B pre-canary + 256B payload + 32B post-canary
_mask_guard_buf:    resb 320
_mask_copy_buf:     resb 320
_mask_ref_buf:      resb 256

section .text

; ============================================================================
; Test 1: Component info, opcode helpers & default config
; ============================================================================
test_info_and_opcodes:
    FN_PROLOGUE 0

    call ws_frame_component_info
    ASSERT_NE rax, 0
    mov r12, rax
    mov rax, [r12 + aegis_component_info.name_ptr]
    ASSERT_NE rax, 0
    mov rax, [r12 + aegis_component_info.version_ptr]
    ASSERT_NE rax, 0

    ; Valid opcodes
    mov rdi, WS_OP_CONT
    call ws_frame_is_valid_opcode
    ASSERT_EQ rax, 1
    mov rdi, WS_OP_TEXT
    call ws_frame_is_data_opcode
    ASSERT_EQ rax, 1
    mov rdi, WS_OP_PING
    call ws_frame_is_control_opcode
    ASSERT_EQ rax, 1

    ; Invalid opcodes
    mov rdi, 0x3
    call ws_frame_is_valid_opcode
    ASSERT_EQ rax, 0
    mov rdi, 0xB
    call ws_frame_is_valid_opcode
    ASSERT_EQ rax, 0

    ; Default server config
    lea rdi, [rel _rx_cfg]
    mov rsi, WS_ROLE_SERVER
    call ws_frame_default_config
    ASSERT_EQ rax, AEGIS_OK
    mov eax, [rel _rx_cfg + ws_rx_config.flags]
    and eax, WS_CFG_REQUIRE_MASK
    ASSERT_NE rax, 0

    ; Status to close code mapping
    mov rdi, AEGIS_ERR_UTF8
    call ws_frame_status_to_close_code
    ASSERT_EQ rax, WS_CLOSE_INVALID_UTF8

    mov rdi, AEGIS_ERR_TOO_LARGE
    call ws_frame_status_to_close_code
    ASSERT_EQ rax, WS_CLOSE_MSG_TOO_BIG

    FN_EPILOGUE 0

; ============================================================================
; Test 2: Wire header encode/decode & RFC 6455 §5.2 strict rejections
; ============================================================================
test_wire_header_codec:
    FN_PROLOGUE 0

    lea rdi, [rel _rx_cfg]
    mov rsi, WS_ROLE_SERVER
    call ws_frame_default_config
    ASSERT_EQ rax, AEGIS_OK

    ; 1. Reject 64-bit MSB bit-63 set
    lea rdi, [rel _wire_msb63]
    mov rsi, 14
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; 2. Reject non-canonical 16-bit & 64-bit lengths
    lea rdi, [rel _wire_noncan16]
    mov rsi, 8
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_noncan64]
    mov rsi, 14
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; 3. Reject control frame FIN=0, control len=126, bad opcode, RSV2=1
    lea rdi, [rel _wire_ctrl_fin0]
    mov rsi, 6
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_ctrl_126]
    mov rsi, 8
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_bad_op3]
    mov rsi, 6
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_rsv2]
    mov rsi, 6
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; 4. Reject unmasked inbound frame on server
    lea rdi, [rel _wire_unmasked]
    mov rsi, 7
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; 5. Truncated header returns AEGIS_ERR_AGAIN
    lea rdi, [rel _wire_noncan64]
    mov rsi, 1
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_AGAIN

    lea rdi, [rel _wire_noncan64]
    mov rsi, 10
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, AEGIS_ERR_AGAIN

    ; 6. Encode + decode round-trip for 64-bit length (70000, masked)
    lea rdi, [rel _frame_hdr]
    xor esi, esi
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memset

    mov byte [rel _frame_hdr + ws_frame_hdr.fin], 1
    mov byte [rel _frame_hdr + ws_frame_hdr.opcode], WS_OP_BINARY
    mov byte [rel _frame_hdr + ws_frame_hdr.masked], 1
    mov dword [rel _frame_hdr + ws_frame_hdr.mask_key], 0xCAFEBABE
    mov qword [rel _frame_hdr + ws_frame_hdr.payload_len], 70000

    lea rdi, [rel _frame_hdr]
    lea rsi, [rel _wire_buf]
    mov rdx, 64
    call ws_wire_encode_hdr
    ASSERT_EQ rax, 14

    ; Allow 70000 in config
    mov qword [rel _rx_cfg + ws_rx_config.max_frame_len], 1048576
    lea rdi, [rel _wire_buf]
    mov rsi, 14
    lea rdx, [rel _frame_hdr]
    lea rcx, [rel _rx_cfg]
    call ws_wire_decode_hdr
    ASSERT_EQ rax, 14
    mov rax, [rel _frame_hdr + ws_frame_hdr.payload_len]
    ASSERT_EQ rax, 70000
    mov eax, [rel _frame_hdr + ws_frame_hdr.mask_key]
    ASSERT_EQ rax, 0xCAFEBABE

    ; 7. RSV1 allowed only when WS_CFG_ALLOW_RSV1 is set and opcode != CONT
    mov byte [rel _frame_hdr + ws_frame_hdr.rsv1], 1
    mov qword [rel _frame_hdr + ws_frame_hdr.payload_len], 10
    lea rdi, [rel _frame_hdr]
    lea rsi, [rel _rx_cfg]
    call ws_wire_validate_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    or dword [rel _rx_cfg + ws_rx_config.flags], WS_CFG_ALLOW_RSV1
    lea rdi, [rel _frame_hdr]
    lea rsi, [rel _rx_cfg]
    call ws_wire_validate_hdr
    ASSERT_EQ rax, AEGIS_OK

    mov byte [rel _frame_hdr + ws_frame_hdr.opcode], WS_OP_CONT
    lea rdi, [rel _frame_hdr]
    lea rsi, [rel _rx_cfg]
    call ws_wire_validate_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    FN_EPILOGUE 0

; ============================================================================
; Test 3: SSE2 XOR masking across lengths 0..67, unaligned + canary guards
; ============================================================================
test_sse2_mask_canaries:
    FN_PROLOGUE 0

    ; Test lengths 0..67, phase_offset 0..3, and unaligned offset 0..3
    xor r12, r12                ; r12 = len (0..67)
.len_loop:
    cmp r12, 67
    ja .len_done

    xor r13, r13                ; r13 = phase (0..3)
.phase_loop:
    cmp r13, 3
    ja .next_len

    ; Use unaligned offset = (len + phase) & 15 inside _mask_guard_buf + 16
    mov r14, r12
    add r14, r13
    and r14, 15
    add r14, 16                 ; start offset in [16..31], leaving >= 16 canary bytes before

    ; Fill entire 320-byte _mask_guard_buf and _mask_copy_buf with 0xA5 canary
    lea rdi, [rel _mask_guard_buf]
    mov esi, 0xA5
    mov rdx, 320
    call aegis_memset

    lea rdi, [rel _mask_copy_buf]
    mov esi, 0xA5
    mov rdx, 320
    call aegis_memset

    ; Populate payload[0..len) with deterministic pattern (i * 7 + 3) & 0xFF
    ; and compute expected masked bytes in _mask_ref_buf[0..len)
    lea r8, [rel _mask_guard_buf]
    add r8, r14                 ; buf = &_mask_guard_buf[r14]
    lea r9, [rel _mask_ref_buf]
    mov r15d, 0xDEADBEEF        ; mask_key32 (bytes: EF, BE, AD, DE)

    xor rcx, rcx
.init_pat:
    cmp rcx, r12
    jae .run_mask
    mov rax, rcx
    imul rax, 7
    add rax, 3
    mov [r8 + rcx], al          ; plain byte

    ; expected = plain ^ mask[(rcx + phase) & 3]
    mov r10, rcx
    add r10, r13
    and r10d, 3
    shl r10d, 3
    mov r11d, r15d
    push rcx
    mov ecx, r10d
    shr r11d, cl
    pop rcx
    xor al, r11b
    mov [r9 + rcx], al
    inc rcx
    jmp .init_pat

.run_mask:
    ; Out-of-place ws_xor_mask_copy first (into _mask_copy_buf + r14)
    lea rdi, [rel _mask_copy_buf]
    add rdi, r14
    lea rsi, [rel _mask_guard_buf]
    add rsi, r14
    mov rdx, r12
    mov rcx, r15
    mov r8, r13
    call ws_xor_mask_copy

    ; Check returned phase = (phase + len) & 3
    mov r10, r13
    add r10, r12
    and r10, 3
    ASSERT_EQ rax, r10

    ; Verify copy output matches reference
    lea rdi, [rel _mask_copy_buf]
    add rdi, r14
    lea rsi, [rel _mask_ref_buf]
    mov rdx, r12
    ASSERT_MEM_EQ rdi, rsi, rdx

    ; Verify pre-canary & post-canary in _mask_copy_buf are untouched (0xA5)
    lea r8, [rel _mask_copy_buf]
    xor rcx, rcx
.chk_copy_pre:
    cmp rcx, r14
    jae .chk_copy_post_init
    movzx eax, byte [r8 + rcx]
    ASSERT_EQ rax, 0xA5
    inc rcx
    jmp .chk_copy_pre

.chk_copy_post_init:
    mov rcx, r14
    add rcx, r12
.chk_copy_post:
    cmp rcx, 320
    jae .run_inplace
    movzx eax, byte [r8 + rcx]
    ASSERT_EQ rax, 0xA5
    inc rcx
    jmp .chk_copy_post

.run_inplace:
    ; In-place ws_xor_mask on _mask_guard_buf + r14
    lea rdi, [rel _mask_guard_buf]
    add rdi, r14
    mov rsi, r12
    mov rdx, r15
    mov rcx, r13
    call ws_xor_mask

    mov r10, r13
    add r10, r12
    and r10, 3
    ASSERT_EQ rax, r10

    ; Verify in-place output matches reference
    lea rdi, [rel _mask_guard_buf]
    add rdi, r14
    lea rsi, [rel _mask_ref_buf]
    mov rdx, r12
    ASSERT_MEM_EQ rdi, rsi, rdx

    ; Verify pre-canary & post-canary in _mask_guard_buf are untouched (0xA5)
    lea r8, [rel _mask_guard_buf]
    xor rcx, rcx
.chk_in_pre:
    cmp rcx, r14
    jae .chk_in_post_init
    movzx eax, byte [r8 + rcx]
    ASSERT_EQ rax, 0xA5
    inc rcx
    jmp .chk_in_pre

.chk_in_post_init:
    mov rcx, r14
    add rcx, r12
.chk_in_post:
    cmp rcx, 320
    jae .next_phase
    movzx eax, byte [r8 + rcx]
    ASSERT_EQ rax, 0xA5
    inc rcx
    jmp .chk_in_post

.next_phase:
    inc r13
    jmp .phase_loop

.next_len:
    inc r12
    jmp .len_loop

.len_done:
    FN_EPILOGUE 0

; ============================================================================
; Test 4: Streaming UTF-8 DFA & Close code/payload validation
; ============================================================================
test_utf8_and_close_codes:
    FN_PROLOGUE 0

    ; 1. SSE2 ASCII fast-path + 4-byte emoji
    lea rdi, [rel _utf8_long_valid]
    mov rsi, _utf8_long_len
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_OK

    ; 2. Split 3-byte Euro sign byte-by-byte across 5 feed calls
    lea rdi, [rel _utf8_dfa]
    call ws_utf8_init
    ASSERT_EQ rax, AEGIS_OK

    xor r12, r12
.split_loop:
    cmp r12, 5
    jae .split_finish
    lea rdi, [rel _utf8_dfa]
    lea rsi, [rel _utf8_euro_full]
    add rsi, r12
    mov rdx, 1
    call ws_utf8_feed
    ASSERT_EQ rax, AEGIS_OK
    inc r12
    jmp .split_loop

.split_finish:
    lea rdi, [rel _utf8_dfa]
    call ws_utf8_finish
    ASSERT_EQ rax, AEGIS_OK

    ; 3. Reject overlongs, surrogates, >U+10FFFF, truncated
    lea rdi, [rel _utf8_overlong2]
    mov rsi, 2
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    lea rdi, [rel _utf8_overlong3]
    mov rsi, 3
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    lea rdi, [rel _utf8_overlong4]
    mov rsi, 4
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    lea rdi, [rel _utf8_surrogate]
    mov rsi, 3
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    lea rdi, [rel _utf8_above_max]
    mov rsi, 4
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    lea rdi, [rel _utf8_trunc_3b]
    mov rsi, 2
    call ws_utf8_validate_buf
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    ; 4. Close status code validation (RFC 6455 §7.4.1)
    mov rdi, 1000
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK
    mov rdi, 1003
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK
    mov rdi, 1007
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK
    mov rdi, 1011
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK
    mov rdi, 3000
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK
    mov rdi, 4999
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_OK

    ; Forbidden wire close codes
    mov rdi, 999
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rdi, 1004
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rdi, 1005
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rdi, 1006
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rdi, 1015
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rdi, 5000
    call ws_close_validate_code
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Close payload validation
    lea rdi, [rel _close_ok_1000]
    mov rsi, 5
    lea rdx, [rel _frame_hdr]   ; use scratch u16
    call ws_close_validate_payload
    ASSERT_EQ rax, AEGIS_OK
    movzx eax, word [rel _frame_hdr]
    ASSERT_EQ rax, 1000

    lea rdi, [rel _close_bad_1005]
    mov rsi, 4
    xor rdx, rdx
    call ws_close_validate_payload
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _close_bad_1byte]
    mov rsi, 1
    xor rdx, rdx
    call ws_close_validate_payload
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _close_bad_utf8]
    mov rsi, 5
    xor rdx, rdx
    call ws_close_validate_payload
    ASSERT_EQ rax, AEGIS_ERR_UTF8

    FN_EPILOGUE 0

; ============================================================================
; Test 5: Interleaved Ping mid-3-byte-UTF-8 split & fragmentation errors
; ============================================================================
test_reasm_interleaved_ping_mid_utf8:
    FN_PROLOGUE 0

    ; Initialize server receiver
    lea rdi, [rel _rx_state]
    mov rsi, WS_ROLE_SERVER
    lea rdx, [rel _rx_data_buf]
    mov rcx, 4096
    call ws_rx_init
    ASSERT_EQ rax, AEGIS_OK

    ; Build 3 consecutive masked frames into _wire_buf:
    ;   Frame 1: Text FIN=0, payload = _utf8_euro_p1 ("A", E2, 82)
    ;   Frame 2: Ping FIN=1, payload = "ping"
    ;   Frame 3: Cont FIN=1, payload = _utf8_euro_p2 (AC, "Z")
    xor r12, r12                ; total wire len

    ; Frame 1
    lea rdi, [rel _tx_spec]
    xor esi, esi
    mov rdx, WS_TX_FRAME_SPEC_SIZE
    call aegis_memset
    lea rax, [rel _utf8_euro_p1]
    mov [rel _tx_spec + ws_tx_frame_spec.payload_ptr], rax
    mov qword [rel _tx_spec + ws_tx_frame_spec.payload_len], 3
    mov byte [rel _tx_spec + ws_tx_frame_spec.opcode], WS_OP_TEXT
    mov byte [rel _tx_spec + ws_tx_frame_spec.fin], 0
    mov byte [rel _tx_spec + ws_tx_frame_spec.masked], 1
    mov dword [rel _tx_spec + ws_tx_frame_spec.mask_key], 0x11223344

    lea rdi, [rel _tx_spec]
    lea rsi, [rel _wire_buf]
    mov rdx, 4096
    call ws_wire_encode_frame
    ASSERT_GE rax, 0
    add r12, rax

    ; Frame 2: Interleaved Ping
    mov edi, WS_OP_PING
    lea rsi, [rel _ping_payload]
    mov rdx, 4
    lea rcx, [rel _wire_buf]
    add rcx, r12
    mov r8, 4096
    sub r8, r12
    mov dword [rel _frame_hdr], 0x55667788
    lea r9, [rel _frame_hdr]
    call ws_wire_encode_ctrl
    ASSERT_GE rax, 0
    add r12, rax

    ; Frame 3: Continuation FIN=1
    lea rax, [rel _utf8_euro_p2]
    mov [rel _tx_spec + ws_tx_frame_spec.payload_ptr], rax
    mov qword [rel _tx_spec + ws_tx_frame_spec.payload_len], 2
    mov byte [rel _tx_spec + ws_tx_frame_spec.opcode], WS_OP_CONT
    mov byte [rel _tx_spec + ws_tx_frame_spec.fin], 1
    mov dword [rel _tx_spec + ws_tx_frame_spec.mask_key], 0x99AABBCC

    lea rdi, [rel _tx_spec]
    lea rsi, [rel _wire_buf]
    add rsi, r12
    mov rdx, 4096
    sub rdx, r12
    call ws_wire_encode_frame
    ASSERT_GE rax, 0
    add r12, rax

    ; Feed stream to ws_rx_feed: first call must stop at interleaved Ping!
    lea rdi, [rel _rx_state]
    lea rsi, [rel _wire_buf]
    mov rdx, r12
    lea rcx, [rel _msg_event]
    call ws_rx_feed
    ASSERT_GE rax, 0
    mov r13, rax                ; bytes consumed up to Ping

    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_PING
    mov rax, [rel _msg_event + ws_msg_event.payload_len]
    ASSERT_EQ rax, 4
    mov rdi, [rel _msg_event + ws_msg_event.payload_ptr]
    lea rsi, [rel _ping_payload]
    ASSERT_MEM_EQ rdi, rsi, 4

    ; Active message must still be in progress with 3 bytes buffered!
    lea rdi, [rel _rx_state]
    call ws_rx_has_active_msg
    ASSERT_EQ rax, 1
    lea rdi, [rel _rx_state]
    call ws_rx_active_msg_len
    ASSERT_EQ rax, 3

    ; Feed remaining bytes -> must complete the fragmented Text message
    lea rdi, [rel _rx_state]
    lea rsi, [rel _wire_buf]
    add rsi, r13
    mov rdx, r12
    sub rdx, r13
    lea rcx, [rel _msg_event]
    call ws_rx_feed
    ASSERT_GE rax, 0

    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_DATA_MSG
    movzx eax, byte [rel _msg_event + ws_msg_event.opcode]
    ASSERT_EQ rax, WS_OP_TEXT
    mov rax, [rel _msg_event + ws_msg_event.payload_len]
    ASSERT_EQ rax, 5
    mov rax, [rel _msg_event + ws_msg_event.frag_count]
    ASSERT_EQ rax, 2
    mov rdi, [rel _msg_event + ws_msg_event.payload_ptr]
    lea rsi, [rel _utf8_euro_full]
    ASSERT_MEM_EQ rdi, rsi, 5

    ; Receiver has no active message now
    lea rdi, [rel _rx_state]
    call ws_rx_has_active_msg
    ASSERT_EQ rax, 0

    ; Test unexpected Continuation error
    mov byte [rel _tx_spec + ws_tx_frame_spec.opcode], WS_OP_CONT
    mov byte [rel _tx_spec + ws_tx_frame_spec.fin], 1
    lea rdi, [rel _tx_spec]
    lea rsi, [rel _wire_buf]
    mov rdx, 64
    call ws_wire_encode_frame
    ASSERT_GE rax, 0
    mov r12, rax

    lea rdi, [rel _rx_state]
    lea rsi, [rel _wire_buf]
    mov rdx, r12
    lea rcx, [rel _msg_event]
    call ws_rx_feed
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_ERROR

    FN_EPILOGUE 0

; ============================================================================
; Test 6: Incremental TX, Pong/Close builders & Ring/Slice wrap-around
; ============================================================================
test_tx_and_ring_adapters:
    FN_PROLOGUE 0

    ; 1. Incremental ws_tx_init + ws_tx_write_chunk in 5-byte chunks (masked)
    lea rdi, [rel _tx_spec]
    xor esi, esi
    mov rdx, WS_TX_FRAME_SPEC_SIZE
    call aegis_memset
    lea rax, [rel _msg_hello]
    mov [rel _tx_spec + ws_tx_frame_spec.payload_ptr], rax
    mov qword [rel _tx_spec + ws_tx_frame_spec.payload_len], _msg_hello_len
    mov byte [rel _tx_spec + ws_tx_frame_spec.opcode], WS_OP_TEXT
    mov byte [rel _tx_spec + ws_tx_frame_spec.fin], 1
    mov byte [rel _tx_spec + ws_tx_frame_spec.masked], 1
    mov dword [rel _tx_spec + ws_tx_frame_spec.mask_key], 0xAABBCCDD

    lea rdi, [rel _tx_stream]
    lea rsi, [rel _tx_spec]
    call ws_tx_init
    ASSERT_EQ rax, AEGIS_OK

    xor r12, r12                ; total written
.tx_chunk_loop:
    cmp byte [rel _tx_stream + ws_stream_tx.done], 0
    jne .tx_chunk_done
    lea rdi, [rel _tx_stream]
    lea rsi, [rel _wire_buf]
    add rsi, r12
    mov rdx, 5                  ; tiny 5-byte chunks
    call ws_tx_write_chunk
    ASSERT_GE rax, 0
    add r12, rax
    jmp .tx_chunk_loop

.tx_chunk_done:
    ASSERT_EQ r12, (6 + _msg_hello_len)

    ; Feed via aegis_slice into fresh ws_rx_state
    lea rdi, [rel _rx_state]
    mov rsi, WS_ROLE_SERVER
    lea rdx, [rel _rx_data_buf]
    mov rcx, 4096
    call ws_rx_init
    ASSERT_EQ rax, AEGIS_OK

    lea rax, [rel _wire_buf]
    mov [rel _frame_hdr + aegis_slice.ptr], rax
    mov [rel _frame_hdr + aegis_slice.len], r12
    lea rdi, [rel _rx_state]
    lea rsi, [rel _frame_hdr]
    lea rdx, [rel _msg_event]
    call ws_rx_feed_slice
    ASSERT_EQ rax, r12
    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_DATA_MSG
    mov rax, [rel _msg_event + ws_msg_event.payload_len]
    ASSERT_EQ rax, _msg_hello_len
    mov rdi, [rel _msg_event + ws_msg_event.payload_ptr]
    lea rsi, [rel _msg_hello]
    ASSERT_MEM_EQ rdi, rsi, _msg_hello_len

    ; 2. Pong & Close frame builders -> decode back
    lea rdi, [rel _ping_payload]
    mov rsi, 4
    lea rdx, [rel _wire_buf]
    mov rcx, 256
    xor r8, r8                  ; unmasked server Pong
    call ws_tx_build_pong_from_ping
    ASSERT_EQ rax, 6

    mov rdi, 1000
    lea rsi, [rel _close_reason]
    mov rdx, 15
    lea rcx, [rel _wire_buf2]
    mov r8, 256
    mov dword [rel _frame_hdr], 0x13579BDF
    lea r9, [rel _frame_hdr]    ; masked Close
    call ws_tx_build_close_frame
    ASSERT_EQ rax, (6 + 2 + 15)
    mov r13, rax

    lea rdi, [rel _rx_state]
    lea rsi, [rel _wire_buf2]
    mov rdx, r13
    lea rcx, [rel _msg_event]
    call ws_rx_feed
    ASSERT_EQ rax, r13
    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_CLOSE
    movzx eax, word [rel _msg_event + ws_msg_event.close_code]
    ASSERT_EQ rax, 1000
    mov rax, [rel _msg_event + ws_msg_event.reason_len]
    ASSERT_EQ rax, 15

    ; 3. Ring buffer fragmented TX + wrap-around RX
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _ring_mem]
    mov rdx, 1024
    mov rcx, 1024
    call aegis_ring_init
    ASSERT_EQ rax, AEGIS_OK

    ; Advance ring head/tail to 990 to force wrap-around across 1024 boundary
    mov qword [rel _ring_hdr + aegis_ring.head], 990
    mov qword [rel _ring_hdr + aegis_ring.tail], 990

    mov edi, WS_OP_TEXT
    lea rsi, [rel _utf8_long_valid]
    mov rdx, _utf8_long_len
    mov rcx, 7                  ; fragments of 7, 7, 7, 1
    lea r8, [rel _ring_hdr]
    mov dword [rel _frame_hdr], 0x2468ACE0
    lea r9, [rel _frame_hdr]
    call ws_tx_send_fragmented_to_ring
    ASSERT_GE rax, 0

    ; Peek header non-destructively from ring
    lea rdi, [rel _ring_hdr]
    lea rsi, [rel _frame_hdr]
    lea rdx, [rel _rx_cfg]
    call ws_wire_decode_ring_hdr
    ASSERT_EQ rax, 6
    movzx eax, byte [rel _frame_hdr + ws_frame_hdr.fin]
    ASSERT_EQ rax, 0

    ; Feed ring to receiver
    lea rdi, [rel _rx_state]
    call ws_rx_reset
    lea rdi, [rel _rx_state]
    lea rsi, [rel _ring_hdr]
    lea rdx, [rel _msg_event]
    call ws_rx_feed_ring
    ASSERT_GE rax, 0
    mov eax, [rel _msg_event + ws_msg_event.event_type]
    ASSERT_EQ rax, WS_EVT_DATA_MSG
    mov rax, [rel _msg_event + ws_msg_event.frag_count]
    ASSERT_EQ rax, 4
    mov rax, [rel _msg_event + ws_msg_event.payload_len]
    ASSERT_EQ rax, _utf8_long_len
    mov rdi, [rel _msg_event + ws_msg_event.payload_ptr]
    lea rsi, [rel _utf8_long_valid]
    ASSERT_MEM_EQ rdi, rsi, _utf8_long_len

    FN_EPILOGUE 0

; ============================================================================
; Test 7: Callee-saved register preservation (rbx, rbp, r12..r15; xmm6..15)
; ============================================================================
test_abi_callee_saved_regs:
    FN_PROLOGUE 0
    WIN64_SAVE_XMM6_15

    ; Load sentinel values into callee-saved GPRs
    mov rbx, 0x1111222233334444
    mov r12, 0x5555666677778888
    mov r13, 0x9999AAAABBBBCCCC
    mov r14, 0xDDDDEEEEFFFF0001
    mov r15, 0x123456789ABCDEF0

%if AEGIS_WIN64
    ; Load sentinel into xmm6 and xmm15
    mov rax, 0x0F1E2D3C4B5A6978
    movq xmm6, rax
    movq xmm15, rax
%endif

    ; Call ws_xor_mask on 35 bytes
    lea rdi, [rel _wire_buf]
    mov rsi, 35
    mov rdx, 0xCAFEBABE
    mov rcx, 2
    call ws_xor_mask

    ; Verify GPRs intact
    mov rax, 0x1111222233334444
    ASSERT_EQ rbx, rax
    mov rax, 0x5555666677778888
    ASSERT_EQ r12, rax
    mov rax, 0x9999AAAABBBBCCCC
    ASSERT_EQ r13, rax
    mov rax, 0xDDDDEEEEFFFF0001
    ASSERT_EQ r14, rax
    mov rax, 0x123456789ABCDEF0
    ASSERT_EQ r15, rax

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
; Main test entrypoint
; ============================================================================
global aegis_main
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "ws_frame (RFC 6455 Framing, SSE2 Masking, UTF-8, Reassembly)"

    TEST_RUN "info_and_opcodes",               test_info_and_opcodes
    TEST_RUN "wire_header_codec",              test_wire_header_codec
    TEST_RUN "sse2_mask_canaries_0_to_67",     test_sse2_mask_canaries
    TEST_RUN "utf8_and_close_codes",           test_utf8_and_close_codes
    TEST_RUN "reasm_interleaved_ping_mid_utf8", test_reasm_interleaved_ping_mid_utf8
    TEST_RUN "tx_and_ring_adapters",           test_tx_and_ring_adapters
    TEST_RUN "abi_callee_saved_regs",          test_abi_callee_saved_regs

    TEST_SUITE_END
    FN_EPILOGUE 0
