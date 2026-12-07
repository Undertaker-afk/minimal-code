; ============================================================================
; src/ws_frame/ws_wire.asm — RFC 6455 Wire Header Decoder & Encoder
; ============================================================================
; Implements RFC 6455 §5.2 WebSocket base framing protocol:
;   - 2..14 byte frame header parsing with strict canonical length checks
;   - 64-bit length MSB bit-63 rejection (must be < 2^63)
;   - Server inbound MASK=1 enforcement & client MASK=0 enforcement
;   - RSV1..3 validation (RSV2/RSV3 always 0; RSV1 only if negotiated on
;     first data frame 0x1/0x2 per RFC 7692)
;   - Control frame validation (opcode 0x8..0xA: FIN=1, RSV=0, len <= 125)
;   - Frame header & complete frame encoding (with optional SSE2 masking)
; ============================================================================
default rel

%include "ws_frame.inc"

extern aegis_memset
extern aegis_memcpy
extern ws_frame_is_valid_opcode
extern ws_frame_is_control_opcode
extern ws_frame_is_data_opcode
extern ws_xor_mask_copy

section .text
global ws_wire_peek_hdr_needed
global ws_wire_validate_hdr
global ws_wire_decode_hdr
global ws_wire_hdr_size
global ws_wire_encode_hdr
global ws_wire_encode_frame
global ws_wire_encode_ctrl

; ----------------------------------------------------------------------------
; ws_wire_peek_hdr_needed(rdi=buf, rsi=avail_len) -> rax = needed_bytes or err
; Purpose:   Inspects the first 2 bytes of an incoming WebSocket frame to
;            determine the total wire header length (2..14 bytes).
; Inputs:    rdi = pointer to incoming wire bytes
;            rsi = number of available bytes at rdi
; Return:    rax = total header bytes needed (2..14),
;                  AEGIS_ERR_AGAIN (-3) if avail_len < 2,
;                  AEGIS_ERR_INVAL (-1) if buf == NULL and avail_len > 0.
; Clobbers:  rax, rcx, rdx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_wire_peek_hdr_needed:
    cmp rsi, 2
    jb .need_more
    test rdi, rdi
    jz .inval

    movzx ecx, byte [rdi + 1]   ; byte 1: MASK (bit 7) | len7 (bits 0..6)
    mov eax, 2                  ; base 2 bytes

    ; Add 4 bytes if MASK bit is set
    test ecx, WS_WIRE_MASK_BIT
    jz .check_len7
    add eax, WS_MASK_KEY_LEN

.check_len7:
    and ecx, WS_WIRE_LEN7_MASK
    cmp ecx, WS_LEN_EXT16_MARKER
    jb .done
    je .ext16
    ; len7 == 127 -> 8-byte extended length
    add eax, 8
    ret
.ext16:
    add eax, 2
.done:
    ret

.need_more:
    test rsi, rsi
    jz .ret_again
    test rdi, rdi
    jz .inval
.ret_again:
    mov rax, AEGIS_ERR_AGAIN
    ret

.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_wire_validate_hdr(rdi=const ws_frame_hdr*, rsi=const ws_rx_config*) -> rax
; Purpose:   Validates a decoded ws_frame_hdr against RFC 6455 §5.2 and the
;            caller's ws_rx_config (if non-NULL).
; Inputs:    rdi = pointer to ws_frame_hdr
;            rsi = pointer to ws_rx_config (may be NULL for pure RFC checks)
; Return:    rax = AEGIS_OK (0),
;                  AEGIS_ERR_INVAL (-1) if hdr == NULL,
;                  AEGIS_ERR_PROTOCOL (-7) on RFC 6455 violation,
;                  AEGIS_ERR_TOO_LARGE (-12) if payload_len exceeds max_frame_len.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_wire_validate_hdr:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; r12 = ws_frame_hdr*
    mov r13, rsi                ; r13 = ws_rx_config* (may be NULL)

    ; 1. Validate opcode (0x0..0x2 or 0x8..0xA)
    movzx edi, byte [r12 + ws_frame_hdr.opcode]
    call ws_frame_is_valid_opcode
    test eax, eax
    jz .proto_err

    ; 2. RSV2 and RSV3 must always be 0
    cmp byte [r12 + ws_frame_hdr.rsv2], 0
    jne .proto_err
    cmp byte [r12 + ws_frame_hdr.rsv3], 0
    jne .proto_err

    ; 3. 64-bit payload_len must have MSB bit 63 == 0 (< 2^63)
    mov r14, [r12 + ws_frame_hdr.payload_len]
    test r14, r14
    js .proto_err

    ; 4. Control frame vs Data frame checks
    movzx r15d, byte [r12 + ws_frame_hdr.opcode]
    cmp r15d, WS_OP_CLOSE
    jb .data_frame

    ; --- Control frame (0x8..0xA) ---
    ; Must have FIN == 1
    cmp byte [r12 + ws_frame_hdr.fin], 1
    jne .proto_err
    ; Must have RSV1 == 0
    cmp byte [r12 + ws_frame_hdr.rsv1], 0
    jne .proto_err
    ; Payload length must be <= 125 (and <= cfg.max_ctrl_len if configured)
    cmp r14, WS_MAX_CTRL_PAYLOAD
    ja .proto_err
    test r13, r13
    jz .check_mask_rules
    mov rax, [r13 + ws_rx_config.max_ctrl_len]
    test rax, rax
    jz .check_mask_rules
    cmp r14, rax
    ja .proto_err
    jmp .check_mask_rules

.data_frame:
    ; --- Data frame (0x0..0x2) ---
    ; RSV1 is only allowed if cfg != NULL, WS_CFG_ALLOW_RSV1 is set,
    ; and opcode != WS_OP_CONT (RFC 7692 §6.1).
    cmp byte [r12 + ws_frame_hdr.rsv1], 0
    je .check_data_len
    test r13, r13
    jz .proto_err
    test dword [r13 + ws_rx_config.flags], WS_CFG_ALLOW_RSV1
    jz .proto_err
    cmp r15d, WS_OP_CONT
    je .proto_err

.check_data_len:
    test r13, r13
    jz .check_mask_rules
    mov rax, [r13 + ws_rx_config.max_frame_len]
    test rax, rax
    jnz .have_max_frame
    mov rax, WS_DEFAULT_MAX_FRAME_LEN
.have_max_frame:
    cmp r14, rax
    ja .too_large

.check_mask_rules:
    test r13, r13
    jz .ok
    mov eax, [r13 + ws_rx_config.flags]
    movzx ecx, byte [r12 + ws_frame_hdr.masked]

    test eax, WS_CFG_REQUIRE_MASK
    jz .check_forbid_mask
    test ecx, ecx
    jz .proto_err

.check_forbid_mask:
    test eax, WS_CFG_FORBID_MASK
    jz .ok
    test ecx, ecx
    jnz .proto_err

.ok:
    xor eax, eax
    FN_EPILOGUE 0

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.too_large:
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_wire_decode_hdr(rdi=buf, rsi=len, rdx=ws_frame_hdr*, rcx=const ws_rx_config*) -> rax
; Purpose:   Decodes a 2..14 byte RFC 6455 frame header from buf[0..len) into
;            ws_frame_hdr* and validates it against RFC 6455 and cfg.
; Inputs:    rdi = wire byte buffer
;            rsi = available byte count
;            rdx = output ws_frame_hdr* (64 bytes)
;            rcx = optional ws_rx_config* (may be NULL)
; Return:    rax = decoded header length (2..14) on success,
;                  AEGIS_ERR_AGAIN (-3) if more bytes are needed,
;                  AEGIS_ERR_PROTOCOL (-7) on framing/canonical/mask error,
;                  AEGIS_ERR_TOO_LARGE (-12) if payload_len > max_frame_len,
;                  AEGIS_ERR_INVAL (-1) on NULL pointer.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_wire_decode_hdr:
    FN_PROLOGUE 0
    test rdx, rdx
    jz .inval
    cmp rsi, 2
    jb .check_short_inval
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; buf
    mov r13, rsi                ; avail_len
    mov r14, rdx                ; ws_frame_hdr*
    mov r15, rcx                ; ws_rx_config*

    ; Determine exact header byte length needed before parsing extended fields
    call ws_wire_peek_hdr_needed
    test rax, rax
    js .ret_err
    cmp r13, rax
    jb .need_more
    mov rbx, rax                ; rbx = expected hdr_len (2..14)

    ; Zero-initialize output ws_frame_hdr (64 bytes)
    mov rdi, r14
    xor esi, esi
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memset

    ; Parse byte 0: FIN | RSV1 | RSV2 | RSV3 | OPCODE
    movzx eax, byte [r12]
    mov ecx, eax
    shr ecx, 7
    mov [r14 + ws_frame_hdr.fin], cl

    mov ecx, eax
    shr ecx, 6
    and ecx, 1
    mov [r14 + ws_frame_hdr.rsv1], cl

    mov ecx, eax
    shr ecx, 5
    and ecx, 1
    mov [r14 + ws_frame_hdr.rsv2], cl

    mov ecx, eax
    shr ecx, 4
    and ecx, 1
    mov [r14 + ws_frame_hdr.rsv3], cl

    and eax, WS_WIRE_OPCODE_MASK
    mov [r14 + ws_frame_hdr.opcode], al

    ; Set header flags for control / compressed
    xor r8d, r8d                ; hdr.flags accumulator
    cmp eax, WS_OP_CLOSE
    jb .check_comp_flag
    or r8d, WS_HDR_F_CONTROL
    jmp .parse_b1
.check_comp_flag:
    cmp byte [r14 + ws_frame_hdr.rsv1], 0
    je .parse_b1
    or r8d, WS_HDR_F_COMPRESSED

.parse_b1:
    ; Parse byte 1: MASK | LEN7
    movzx eax, byte [r12 + 1]
    mov ecx, eax
    shr ecx, 7
    mov [r14 + ws_frame_hdr.masked], cl

    and eax, WS_WIRE_LEN7_MASK
    mov r9, 2                   ; current offset in buf

    cmp eax, WS_LEN_EXT16_MARKER
    jb .len_7bit
    je .len_16bit

    ; --- 64-bit extended length (len7 == 127) ---
    mov rax, [r12 + 2]
    bswap rax
    ; Strict RFC 6455 §5.2: most significant bit MUST be 0
    test rax, rax
    js .proto_err
    ; Canonical encoding check: 64-bit form MUST NOT encode values < 65536
    cmp rax, WS_LEN_EXT64_MIN
    jb .proto_err
    or r8d, WS_HDR_F_EXT64
    mov r9, 10
    jmp .store_len

.len_16bit:
    ; --- 16-bit extended length (len7 == 126) ---
    movzx eax, word [r12 + 2]
    xchg al, ah
    ; Canonical encoding check: 16-bit form MUST NOT encode values < 126
    cmp eax, WS_LEN_EXT16_MIN
    jb .proto_err
    or r8d, WS_HDR_F_EXT16
    mov r9, 4
    jmp .store_len

.len_7bit:
    ; eax already holds 0..125
    mov r9, 2

.store_len:
    mov [r14 + ws_frame_hdr.payload_len], rax
    mov [r14 + ws_frame_hdr.flags], r8b

    ; Read optional 4-byte masking key (wire byte 0 in bits 0..7)
    cmp byte [r14 + ws_frame_hdr.masked], 0
    je .finish_hdr
    mov eax, [r12 + r9]
    mov [r14 + ws_frame_hdr.mask_key], eax
    add r9, 4

.finish_hdr:
    mov [r14 + ws_frame_hdr.hdr_len], r9b

    ; Validate semantic rules against RFC 6455 and ws_rx_config
    mov rdi, r14
    mov rsi, r15
    call ws_wire_validate_hdr
    test rax, rax
    js .ret_err

    mov rax, rbx                ; return decoded header length (2..14)
    FN_EPILOGUE 0

.check_short_inval:
    test rsi, rsi
    jz .need_more
    test rdi, rdi
    jz .inval
.need_more:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
.ret_err:
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_wire_hdr_size(rdi=payload_len, rsi=masked) -> rax = hdr_len (2..14) or err
; Purpose:   Computes exact RFC 6455 wire header size for given length & mask.
; Inputs:    rdi = payload_len (must have bit 63 == 0)
;            rsi = 0 if unmasked, non-zero if masked
; Return:    rax = 2..14, or AEGIS_ERR_INVAL (-1) if payload_len >= 2^63.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_wire_hdr_size:
    test rdi, rdi
    js .inval
    mov eax, 2
    cmp rdi, WS_LEN_EXT64_MIN
    jae .ext64
    cmp rdi, WS_LEN_EXT16_MIN
    jae .ext16
    jmp .check_mask
.ext64:
    add eax, 8
    jmp .check_mask
.ext16:
    add eax, 2
.check_mask:
    test rsi, rsi
    jz .done
    add eax, WS_MASK_KEY_LEN
.done:
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_wire_encode_hdr(rdi=const ws_frame_hdr*, rsi=out_buf, rdx=out_cap) -> rax
; Purpose:   Serializes a ws_frame_hdr into 2..14 RFC 6455 wire bytes.
; Inputs:    rdi = const ws_frame_hdr*
;            rsi = destination byte buffer
;            rdx = destination buffer capacity
; Return:    rax = header bytes written (2..14),
;                  AEGIS_ERR_INVAL (-1) on NULL pointer,
;                  AEGIS_ERR_PROTOCOL (-7) on invalid opcode/control/RSV/MSB,
;                  AEGIS_ERR_OVERFLOW (-5) if out_cap < needed header bytes.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_wire_encode_hdr:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; hdr*
    mov r13, rsi                ; out_buf
    mov r14, rdx                ; out_cap

    ; Validate opcode
    movzx edi, byte [r12 + ws_frame_hdr.opcode]
    call ws_frame_is_valid_opcode
    test eax, eax
    jz .proto_err

    ; RSV2 and RSV3 must be 0
    cmp byte [r12 + ws_frame_hdr.rsv2], 0
    jne .proto_err
    cmp byte [r12 + ws_frame_hdr.rsv3], 0
    jne .proto_err

    ; Payload length bit 63 must be 0
    mov r15, [r12 + ws_frame_hdr.payload_len]
    test r15, r15
    js .proto_err

    ; Control frame checks: FIN=1, RSV1=0, len <= 125
    movzx eax, byte [r12 + ws_frame_hdr.opcode]
    cmp eax, WS_OP_CLOSE
    jb .check_cont_rsv
    cmp byte [r12 + ws_frame_hdr.fin], 1
    jne .proto_err
    cmp byte [r12 + ws_frame_hdr.rsv1], 0
    jne .proto_err
    cmp r15, WS_MAX_CTRL_PAYLOAD
    ja .proto_err
    jmp .calc_size

.check_cont_rsv:
    ; Continuation frame must not set RSV1
    cmp eax, WS_OP_CONT
    jne .calc_size
    cmp byte [r12 + ws_frame_hdr.rsv1], 0
    jne .proto_err

.calc_size:
    mov rdi, r15
    movzx esi, byte [r12 + ws_frame_hdr.masked]
    call ws_wire_hdr_size
    test rax, rax
    js .proto_err
    mov rbx, rax                ; rbx = needed hdr_len (2..14)
    cmp r14, rbx
    jb .overflow

    ; Encode byte 0: FIN | RSV1 | OPCODE
    movzx eax, byte [r12 + ws_frame_hdr.opcode]
    and eax, WS_WIRE_OPCODE_MASK
    cmp byte [r12 + ws_frame_hdr.fin], 0
    je .no_fin
    or eax, WS_WIRE_FIN_BIT
.no_fin:
    cmp byte [r12 + ws_frame_hdr.rsv1], 0
    je .no_rsv1
    or eax, WS_WIRE_RSV1_BIT
.no_rsv1:
    mov [r13], al

    ; Encode byte 1: MASK | len7
    xor ecx, ecx
    cmp byte [r12 + ws_frame_hdr.masked], 0
    je .encode_len
    mov ecx, WS_WIRE_MASK_BIT

.encode_len:
    cmp r15, WS_LEN_EXT64_MIN
    jae .write_ext64
    cmp r15, WS_LEN_EXT16_MIN
    jae .write_ext16

    ; 7-bit length
    or ecx, r15d
    mov [r13 + 1], cl
    mov r9, 2
    jmp .write_mask

.write_ext16:
    or ecx, WS_LEN_EXT16_MARKER
    mov [r13 + 1], cl
    mov eax, r15d
    xchg al, ah
    mov [r13 + 2], ax
    mov r9, 4
    jmp .write_mask

.write_ext64:
    or ecx, WS_LEN_EXT64_MARKER
    mov [r13 + 1], cl
    mov rax, r15
    bswap rax
    mov [r13 + 2], rax
    mov r9, 10

.write_mask:
    cmp byte [r12 + ws_frame_hdr.masked], 0
    je .done
    mov eax, [r12 + ws_frame_hdr.mask_key]
    mov [r13 + r9], eax

.done:
    mov rax, rbx
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_wire_encode_frame(rdi=const ws_tx_frame_spec*, rsi=out_buf, rdx=out_cap) -> rax
; Purpose:   Encodes a complete WebSocket frame (2..14 byte header + payload,
;            masked via SSE2 if spec->masked != 0) into out_buf.
; Inputs:    rdi = const ws_tx_frame_spec*
;            rsi = destination buffer
;            rdx = destination capacity
; Return:    rax = total wire bytes written (hdr_len + payload_len),
;                  or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 64 (stack-allocated ws_frame_hdr).
; ----------------------------------------------------------------------------
ws_wire_encode_frame:
    FN_PROLOGUE WS_FRAME_HDR_SIZE
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                ; spec*
    mov r13, rsi                ; out_buf
    mov r14, rdx                ; out_cap

    ; Validate payload pointer if payload_len > 0
    mov r15, [r12 + ws_tx_frame_spec.payload_len]
    test r15, r15
    js .proto_err
    jz .build_hdr
    cmp qword [r12 + ws_tx_frame_spec.payload_ptr], 0
    je .inval

.build_hdr:
    mov rdi, rbp
    xor esi, esi
    mov rdx, WS_FRAME_HDR_SIZE
    call aegis_memset

    mov al, [r12 + ws_tx_frame_spec.fin]
    mov [rbp + ws_frame_hdr.fin], al
    mov al, [r12 + ws_tx_frame_spec.rsv1]
    mov [rbp + ws_frame_hdr.rsv1], al
    mov al, [r12 + ws_tx_frame_spec.opcode]
    mov [rbp + ws_frame_hdr.opcode], al
    mov al, [r12 + ws_tx_frame_spec.masked]
    mov [rbp + ws_frame_hdr.masked], al
    mov eax, [r12 + ws_tx_frame_spec.mask_key]
    mov [rbp + ws_frame_hdr.mask_key], eax
    mov [rbp + ws_frame_hdr.payload_len], r15

    ; Encode header first
    mov rdi, rbp
    mov rsi, r13
    mov rdx, r14
    call ws_wire_encode_hdr
    test rax, rax
    js .ret_err
    mov rbx, rax                ; rbx = hdr_len

    ; Check total length = hdr_len + payload_len <= out_cap without overflow
    mov r8, r14
    sub r8, rbx                 ; remaining space after header
    cmp r15, r8
    ja .overflow

    test r15, r15
    jz .done

    ; Copy or mask payload into out_buf + hdr_len
    lea rdi, [r13 + rbx]
    mov rsi, [r12 + ws_tx_frame_spec.payload_ptr]
    mov rdx, r15
    cmp byte [r12 + ws_tx_frame_spec.masked], 0
    jne .do_masked
    call aegis_memcpy
    jmp .done

.do_masked:
    mov ecx, [r12 + ws_tx_frame_spec.mask_key]
    movzx r8d, byte [r12 + ws_tx_frame_spec.phase_offset]
    call ws_xor_mask_copy
    test rax, rax
    js .ret_err

.done:
    lea rax, [rbx + r15]        ; total bytes written
    FN_EPILOGUE WS_FRAME_HDR_SIZE

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE WS_FRAME_HDR_SIZE

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE WS_FRAME_HDR_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE WS_FRAME_HDR_SIZE

; ----------------------------------------------------------------------------
; ws_wire_encode_ctrl(rdi=opcode, rsi=payload, rdx=len, rcx=out_buf, r8=out_cap, r9=mask4_ptr) -> rax
; Purpose:   Convenience encoder for RFC 6455 control frames (Close/Ping/Pong).
;            Enforces control opcode (0x8..0xA), FIN=1, RSV=0, and len <= 125.
; Inputs:    rdi = opcode (WS_OP_CLOSE, WS_OP_PING, or WS_OP_PONG)
;            rsi = payload pointer (may be NULL iff len == 0)
;            rdx = payload length (0..125)
;            rcx = output buffer
;            r8  = output buffer capacity
;            r9  = optional pointer to 4-byte mask key (NULL = unmasked)
; Return:    rax = total wire bytes written, or negative AEGIS_ERR_* on error.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0..xmm4.
; Stack:     FN_PROLOGUE 48 (stack-allocated ws_tx_frame_spec).
; ----------------------------------------------------------------------------
ws_wire_encode_ctrl:
    FN_PROLOGUE WS_TX_FRAME_SPEC_SIZE
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; opcode
    mov r13, rsi                ; payload_ptr
    mov r14, rdx                ; payload_len
    mov r15, rcx                ; out_buf
    mov rbx, r8                 ; out_cap

    ; Save r9 (mask4_ptr) across call
    mov [rbp + ws_tx_frame_spec.reserved], r9

    mov rdi, r12
    call ws_frame_is_control_opcode
    test eax, eax
    jz .proto_err
    cmp r14, WS_MAX_CTRL_PAYLOAD
    ja .proto_err

    ; Populate ws_tx_frame_spec on stack (preserve reserved[0] = mask4_ptr)
    mov r9, [rbp + ws_tx_frame_spec.reserved]
    mov [rbp + ws_tx_frame_spec.payload_ptr], r13
    mov [rbp + ws_tx_frame_spec.payload_len], r14
    mov [rbp + ws_tx_frame_spec.opcode], r12b
    mov byte [rbp + ws_tx_frame_spec.fin], 1
    mov byte [rbp + ws_tx_frame_spec.rsv1], 0
    mov byte [rbp + ws_tx_frame_spec.phase_offset], 0
    mov byte [rbp + ws_tx_frame_spec.flags], 0

    test r9, r9
    jz .unmasked
    mov byte [rbp + ws_tx_frame_spec.masked], 1
    mov eax, [r9]
    mov [rbp + ws_tx_frame_spec.mask_key], eax
    jmp .encode
.unmasked:
    mov byte [rbp + ws_tx_frame_spec.masked], 0
    mov dword [rbp + ws_tx_frame_spec.mask_key], 0

.encode:
    mov rdi, rbp
    mov rsi, r15
    mov rdx, rbx
    call ws_wire_encode_frame
    FN_EPILOGUE WS_TX_FRAME_SPEC_SIZE

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE WS_TX_FRAME_SPEC_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE WS_TX_FRAME_SPEC_SIZE
