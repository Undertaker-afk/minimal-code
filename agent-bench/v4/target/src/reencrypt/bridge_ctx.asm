; ============================================================================
; reencrypt/bridge_ctx.asm — Bridge Lifecycle, TLS 1.3 & WS SSE2 Primitives
; ============================================================================
; Implements:
;   - Bridge initialization, ring/vtable/key binding, secure teardown
;   - RFC 8446 §5.1-5.3 TLS 1.3 record header codec, nonce construction,
;     and TLSInnerPlaintext wrap/unwrap (including all-zero & 0x00-tail safety)
;   - RFC 6455 §5.2 WebSocket frame header parser/encoder & SSE2 XOR masking
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern aegis_bswap64

section .text
global reenc_bridge_init
global reenc_bridge_bind_rings
global reenc_bridge_bind_vtables
global reenc_bridge_set_keys
global reenc_bridge_set_coalesce
global reenc_bridge_set_tls_pad
global reenc_bridge_destroy
global reenc_validate_bridge
global reenc_build_tls_nonce
global reenc_parse_tls_hdr
global reenc_encode_tls_hdr
global reenc_unwrap_inner_pt
global reenc_build_inner_pt
global reenc_ws_parse_hdr
global reenc_ws_encode_hdr
global reenc_ws_sse2_mask

; ----------------------------------------------------------------------------
; _reenc_valid_cipher(edi=cipher_id) -> eax = 1 if supported, 0 otherwise
; Internal leaf helper. Accepts ChaCha20-Poly1305 (1) or AES-128-GCM (2).
; ----------------------------------------------------------------------------
_reenc_valid_cipher:
    xor eax, eax
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .ok
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .ok
    ret
.ok:
    mov eax, 1
    ret

; ----------------------------------------------------------------------------
; reenc_bridge_init(rdi=bridge*, rsi=flags) -> rax = AEGIS_OK or err
; Purpose : Initialize a reenc_bridge struct to clean defaults.
; Inputs  : rdi = pointer to reenc_bridge (1984 bytes), rsi = REENC_FLAG_* (0 = default)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rsi

    ; Zero entire bridge structure
    mov rdi, r12
    xor esi, esi
    mov rdx, REENC_BRIDGE_SIZE
    call aegis_memset

    ; Stamp magic & packed version
    mov dword [r12 + reenc_bridge.magic], REENC_MAGIC
    mov eax, (REENC_VERSION_MAJOR << 16) | (REENC_VERSION_MINOR << 8) | REENC_VERSION_PATCH
    mov dword [r12 + reenc_bridge.version], eax
    mov dword [r12 + reenc_bridge.state], REENC_STATE_READY

    ; Behavioral flags (use default if caller passed 0)
    test r13, r13
    jnz .set_flags
    mov r13, REENC_DEFAULT_FLAGS
.set_flags:
    mov [r12 + reenc_bridge.flags], r13

    ; Default policy settings
    mov byte [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_char], '*'
    mov byte [r12 + reenc_bridge.policy + reenc_policy_cfg.comp_mode], REENC_COMP_PASSTHROUGH
    mov qword [r12 + reenc_bridge.policy + reenc_policy_cfg.min_compress_bytes], 64
    mov qword [r12 + reenc_bridge.policy + reenc_policy_cfg.max_frame_bytes], (16 * 1024 * 1024)

    ; Default audit settings
    mov dword [r12 + reenc_bridge.audit + reenc_audit_cfg.max_retired_keys], REENC_MAX_RETIRED_SLOTS
    mov dword [r12 + reenc_bridge.audit + reenc_audit_cfg.strict_zeroize], 1

    ; Default deterministic outbound mask seed (caller may override or supply RNG)
    mov dword [r12 + reenc_bridge.out_mask_seed], 0x5A3C96E1
    mov qword [r12 + reenc_bridge.out_mask_seq], 1

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_validate_bridge(rdi=bridge*) -> rax = AEGIS_OK or negative err
; Purpose : Verify bridge pointer, magic signature, and operational state.
; Inputs  : rdi = reenc_bridge*
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE
; Clobbers: rax
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_validate_bridge:
    test rdi, rdi
    jz .inval
    cmp dword [rdi + reenc_bridge.magic], REENC_MAGIC
    jne .inval
    mov eax, [rdi + reenc_bridge.state]
    cmp eax, REENC_STATE_READY
    je .ok
    cmp eax, REENC_STATE_REKEYING
    je .ok
    cmp eax, REENC_STATE_DRAINING
    je .ok
    mov rax, AEGIS_ERR_BAD_STATE
    ret
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; reenc_bridge_bind_rings(rdi=bridge*, rsi=rx_ring*, rdx=stage_ring*,
;                         rcx=tx_queue*, r8=work_buf, r9=work_cap) -> status
; Purpose : Attach bounded ring buffers, outbound descriptor queue & scratch buf.
; Inputs  : rdi = bridge*, rsi = rx_ring* (opt), rdx = stage_ring* (opt),
;           rcx = reenc_tx_queue*, r8 = work_buf, r9 = work_cap (>= REENC_TLS_MIN_WORK_CAP)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_bind_rings:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx

    call reenc_validate_bridge
    test rax, rax
    jnz .err_ret

    ; tx_queue and work_buf are mandatory for sealing/transcryption
    test r15, r15
    jz .inval
    test r8, r8
    jz .inval
    cmp r9, REENC_TLS_MIN_WORK_CAP
    jb .inval

    mov [r12 + reenc_bridge.rx_ring], r13
    mov [r12 + reenc_bridge.stage_ring], r14
    mov [r12 + reenc_bridge.tx_queue], r15
    mov [r12 + reenc_bridge.work_buf], r8
    mov [r12 + reenc_bridge.work_cap], r9

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_ret:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_bridge_bind_vtables(rdi=bridge*, rsi=aead_a*, rdx=aead_b*,
;                           rcx=hash_vt*, r8=env_cbs*) -> status
; Purpose : Bind AEAD, optional HKDF hash vtable, and deterministic env callbacks.
; Inputs  : rdi = bridge*, rsi = aead_vt_a* (required), rdx = aead_vt_b* (NULL => reuse a),
;           rcx = hash_vt* (optional), r8 = env_cbs* (optional)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_bind_vtables:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    call reenc_validate_bridge
    test rax, rax
    jnz .done

    test r13, r13
    jz .inval
    ; Require both seal & open pointers on Session A vtable
    cmp qword [r13 + aegis_aead_vtable.seal], 0
    je .inval
    cmp qword [r13 + aegis_aead_vtable.open], 0
    je .inval

    ; If Session B vtable omitted, share Session A vtable
    test r14, r14
    jnz .check_b
    mov r14, r13
    jmp .store
.check_b:
    cmp qword [r14 + aegis_aead_vtable.seal], 0
    je .inval
    cmp qword [r14 + aegis_aead_vtable.open], 0
    je .inval

.store:
    mov [r12 + reenc_bridge.aead_vt_a], r13
    mov [r12 + reenc_bridge.aead_vt_b], r14
    mov [r12 + reenc_bridge.hash_vt], r15
    mov [r12 + reenc_bridge.env_cbs], rbx
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_bridge_set_keys(rdi=bridge*, rsi=rx_key*, rdx=tx_key*) -> status
; Purpose : Install initial Session A (rx) and Session B (tx) key material.
; Inputs  : rdi = bridge*, rsi = aegis_key_material* (opt), rdx = aegis_key_material* (opt)
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_UNSUPPORTED
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_set_keys:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    call reenc_validate_bridge
    test rax, rax
    jnz .done

    test r13, r13
    jz .check_tx
    mov edi, [r13 + aegis_key_material.cipher_id]
    call _reenc_valid_cipher
    test eax, eax
    jz .unsupp

    lea rdi, [r12 + reenc_bridge.rx_key]
    mov rsi, r13
    mov rdx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy
    ; Ensure sane default seq_limit if caller passed 0
    cmp qword [r12 + reenc_bridge.rx_key + aegis_key_material.seq_limit], 0
    jne .check_tx
    mov rax, REENC_DEFAULT_SEQ_LIMIT
    mov qword [r12 + reenc_bridge.rx_key + aegis_key_material.seq_limit], rax

.check_tx:
    test r14, r14
    jz .ok
    mov edi, [r14 + aegis_key_material.cipher_id]
    call _reenc_valid_cipher
    test eax, eax
    jz .unsupp

    lea rdi, [r12 + reenc_bridge.tx_key]
    mov rsi, r14
    mov rdx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy
    cmp qword [r12 + reenc_bridge.tx_key + aegis_key_material.seq_limit], 0
    jne .ok
    mov rax, REENC_DEFAULT_SEQ_LIMIT
    mov qword [r12 + reenc_bridge.tx_key + aegis_key_material.seq_limit], rax

.ok:
    xor eax, eax
    FN_EPILOGUE 0
.unsupp:
    mov rax, AEGIS_ERR_UNSUPPORTED
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_bridge_set_coalesce(rdi=bridge*, rsi=buf, rdx=cap) -> status
; Purpose : Bind or clear optional persistent coalescing buffer.
; Inputs  : rdi = bridge*, rsi = buf (or NULL to disable), rdx = cap
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_set_coalesce:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    call reenc_validate_bridge
    test rax, rax
    jnz .done
    test r13, r13
    jz .disable
    cmp r14, 64
    jb .inval
    mov [r12 + reenc_bridge.coalesce_buf], r13
    mov [r12 + reenc_bridge.coalesce_cap], r14
    mov qword [r12 + reenc_bridge.coalesce_len], 0
    xor eax, eax
    FN_EPILOGUE 0
.disable:
    mov qword [r12 + reenc_bridge.coalesce_buf], 0
    mov qword [r12 + reenc_bridge.coalesce_cap], 0
    mov qword [r12 + reenc_bridge.coalesce_len], 0
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_bridge_set_tls_pad(rdi=bridge*, rsi=pad_len) -> status
; Purpose : Set per-record TLSInnerPlaintext trailing padding length.
; Inputs  : rdi = bridge*, rsi = pad_len (0..4096)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_set_tls_pad:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    call reenc_validate_bridge
    test rax, rax
    jnz .done
    cmp r13, 4096
    ja .inval
    mov dword [r12 + reenc_bridge.tls_pad_len], r13d
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_bridge_destroy(rdi=bridge*) -> status
; Purpose : Zeroize all active/retired key material, scratch buf, and mark CLOSED.
; Inputs  : rdi = bridge*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_bridge_destroy:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp dword [rdi + reenc_bridge.magic], REENC_MAGIC
    jne .inval
    mov r12, rdi

    ; Zeroize rx_key and tx_key
    lea rdi, [r12 + reenc_bridge.rx_key]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    lea rdi, [r12 + reenc_bridge.tx_key]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    ; Zeroize all retired key slots
    xor r13d, r13d
.ret_loop:
    cmp r13d, REENC_MAX_RETIRED_SLOTS
    jae .zero_work
    imul rax, r13, REENC_KEY_SLOT_SIZE
    lea rbx, [r12 + reenc_bridge.retired_slots + rax]
    lea rdi, [rbx + reenc_key_slot.mat]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov dword [rbx + reenc_key_slot.slot_state], REENC_KEY_ZEROIZED
    mov dword [rbx + reenc_key_slot.drain_refcnt], 0
    inc r13d
    jmp .ret_loop

.zero_work:
    mov rdi, [r12 + reenc_bridge.work_buf]
    mov rsi, [r12 + reenc_bridge.work_cap]
    test rdi, rdi
    jz .zero_coal
    test rsi, rsi
    jz .zero_coal
    call aegis_zeroize

.zero_coal:
    mov rdi, [r12 + reenc_bridge.coalesce_buf]
    mov rsi, [r12 + reenc_bridge.coalesce_cap]
    test rdi, rdi
    jz .mark_closed
    test rsi, rsi
    jz .mark_closed
    call aegis_zeroize

.mark_closed:
    mov dword [r12 + reenc_bridge.state], REENC_STATE_CLOSED
    mov dword [r12 + reenc_bridge.magic], 0
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_build_tls_nonce(rdi=key_mat*, rsi=seq, rdx=out_nonce12) -> status
; Purpose : Construct RFC 8446 §5.3 12-byte AEAD nonce:
;           nonce = iv XOR (0x00000000 || BE64(seq)).
; Inputs  : rdi = aegis_key_material*, rsi = u64 seq, rdx = 12-byte output buffer
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, r8, r9
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_build_tls_nonce:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    ; First 4 bytes of padded seq are zero -> copy iv[0..3] verbatim
    mov eax, [rdi + aegis_key_material.iv]
    mov [rdx], eax

    ; Last 8 bytes: BE64(seq) XOR iv[4..11]
    mov rax, rsi
    bswap rax
    mov r8, [rdi + aegis_key_material.iv + 4]
    xor rax, r8
    mov [rdx + 4], rax

    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; reenc_parse_tls_hdr(rdi=hdr5, rsi=out_ct*, rdx=out_ver*, rcx=out_len*) -> status
; Purpose : Parse and validate a 5-byte TLS 1.3 TLSCiphertext header.
; Inputs  : rdi = 5-byte wire header, rsi/rdx/rcx = optional output pointers
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, AEGIS_ERR_PROTOCOL, or AEGIS_ERR_RECORD_OVERFLOW
; Clobbers: rax, r8, r9
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_parse_tls_hdr:
    test rdi, rdi
    jz .inval

    movzx r8d, byte [rdi + 0]       ; content_type
    movzx eax, word [rdi + 1]
    xchg al, ah                     ; ax = legacy_version
    cmp eax, 0x0303
    je .ver_ok
    cmp eax, 0x0301
    jne .proto
.ver_ok:
    mov r9d, eax                    ; save legacy_version
    movzx eax, word [rdi + 3]
    xchg al, ah                     ; ax = record length
    cmp eax, REENC_TLS_MAX_CT
    ja .overflow

    test rsi, rsi
    jz .skip_ct
    mov [rsi], r8b
.skip_ct:
    test rdx, rdx
    jz .skip_ver
    mov [rdx], r9w
.skip_ver:
    test rcx, rcx
    jz .ok
    mov [rcx], eax
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    ret

; ----------------------------------------------------------------------------
; reenc_encode_tls_hdr(rdi=out_hdr5, rsi=ct, rdx=payload_len) -> status
; Purpose : Encode a 5-byte TLS 1.3 record header (legacy_version = 0x0303).
; Inputs  : rdi = 5-byte output, sil = content_type, rdx = payload_len (<= 16640)
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_RECORD_OVERFLOW
; Clobbers: rax, rdx
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_encode_tls_hdr:
    test rdi, rdi
    jz .inval
    cmp rdx, REENC_TLS_MAX_CT
    ja .overflow

    mov [rdi + 0], sil
    mov byte [rdi + 1], 0x03
    mov byte [rdi + 2], 0x03
    mov eax, edx
    xchg al, ah
    mov [rdi + 3], ax
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    ret

; ----------------------------------------------------------------------------
; reenc_unwrap_inner_pt(rdi=buf, rsi=len, rdx=out_real_ct*, rcx=out_pt_len*) -> status
; Purpose : Parse TLSInnerPlaintext (content || real_ct || 0x00*pad).
;           Scans backward from len-1 skipping 0x00 bytes without underflow.
;           Correctly preserves trailing 0x00 bytes inside application payload!
; Inputs  : rdi = decrypted buffer, rsi = length, rdx = u8* out_real_ct, rcx = u64* out_pt_len
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_PROTOCOL (all-zero/empty)
; Clobbers: rax, r8
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_unwrap_inner_pt:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .proto
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r8, rsi
.scan_back:
    test r8, r8
    jz .proto                       ; reached index 0 without non-zero byte -> unexpected_message
    dec r8
    movzx eax, byte [rdi + r8]
    test al, al
    jz .scan_back

    ; Found real_content_type at offset r8; payload occupies [0 .. r8)
    mov [rdx], al
    mov [rcx], r8
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; ----------------------------------------------------------------------------
; reenc_build_inner_pt(rdi=pt, rsi=pt_len, rdx=real_ct, rcx=pad_len,
;                      r8=out_buf, r9=out_cap) -> rax = total_len or err
; Purpose : Build TLSInnerPlaintext = pt || real_ct || zeros[pad_len].
;           Supports in-place append when out_buf == pt.
; Inputs  : rdi = pt (may be NULL if pt_len==0), rsi = pt_len, dl = real_ct,
;           rcx = pad_len, r8 = out_buf, r9 = out_cap
; Return  : rax = pt_len + 1 + pad_len, or negative error code
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_build_inner_pt:
    FN_PROLOGUE 0
    test r8, r8
    jz .inval
    test dl, dl
    jz .inval                       ; real_content_type must be non-zero

    ; Check total_len = pt_len + 1 + pad_len without overflow
    mov r12, rsi
    add r12, 1
    jc .overflow
    add r12, rcx
    jc .overflow
    cmp r12, REENC_TLS_MAX_PT
    ja .overflow
    cmp r12, r9
    ja .overflow

    mov r13, r8                     ; out_buf
    mov r14, rsi                    ; pt_len
    mov r15d, edx                   ; real_ct
    mov rbx, rcx                    ; pad_len

    ; Copy plaintext if pt_len > 0 and out_buf != pt
    test r14, r14
    jz .write_ct
    cmp r13, rdi
    je .write_ct
    test rdi, rdi
    jz .inval
    mov rsi, rdi
    mov rdi, r13
    mov rdx, r14
    call aegis_memcpy

.write_ct:
    mov byte [r13 + r14], r15b
    test rbx, rbx
    jz .done

    lea rdi, [r13 + r14 + 1]
    xor esi, esi
    mov rdx, rbx
    call aegis_memset

.done:
    mov rax, r12
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_ws_parse_hdr(rdi=buf, rsi=avail_len, rdx=require_mask,
;                    rcx=allow_rsv1, r8=out_meta*) -> rax = hdr_len or err
; Purpose : Parse & validate an RFC 6455 §5.2 WebSocket frame header.
; Inputs  : rdi = input bytes, rsi = available bytes, rdx = require_mask (0/1),
;           rcx = allow_rsv1 (0/1), r8 = reenc_ws_meta* output
; Return  : rax = header length (2..14), AEGIS_ERR_AGAIN if incomplete, or
;           AEGIS_ERR_PROTOCOL / AEGIS_ERR_INVAL on violation.
; Clobbers: rax, r9, r10, r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_ws_parse_hdr:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test r8, r8
    jz .inval
    cmp rsi, 2
    jb .again

    movzx r9d, byte [rdi + 0]       ; b0: FIN|RSV1..3|OPCODE
    movzx r10d, byte [rdi + 1]      ; b1: MASK|LEN7

    ; Extract FIN, RSV, OPCODE
    mov eax, r9d
    shr eax, 7
    mov [r8 + reenc_ws_meta.fin], al

    mov eax, r9d
    shr eax, 4
    and eax, 0x07
    mov [r8 + reenc_ws_meta.rsv], al

    mov r11d, r9d
    and r11d, 0x0F                  ; opcode
    mov [r8 + reenc_ws_meta.opcode], r11b

    ; Validate opcode: 0..2 or 8..10
    cmp r11d, WS_OP_BINARY
    jbe .opcode_ok
    cmp r11d, WS_OP_CLOSE
    jb .proto
    cmp r11d, WS_OP_PONG
    ja .proto
.opcode_ok:

    ; Validate RSV bits: RSV2(2) and RSV3(1) always forbidden; RSV1(4) only if allow_rsv1 && (TEXT||BINARY)
    test al, 0x03
    jnz .proto
    test al, 0x04
    jz .rsv_ok
    test rcx, rcx
    jz .proto
    cmp r11d, WS_OP_TEXT
    je .rsv_ok
    cmp r11d, WS_OP_BINARY
    jne .proto
.rsv_ok:

    ; Extract MASK and LEN7
    mov eax, r10d
    shr eax, 7
    mov [r8 + reenc_ws_meta.masked], al
    test rdx, rdx
    jz .mask_req_ok
    test al, al
    jz .proto                       ; client/inbound frame missing mandatory MASK
.mask_req_ok:
    mov r10d, r10d
    and r10d, 0x7F                  ; len7

    ; Control frame rules (opcode >= 8): FIN=1 and len7 <= 125
    cmp r11d, WS_OP_CLOSE
    jb .decode_len
    cmp byte [r8 + reenc_ws_meta.fin], 1
    jne .proto
    cmp r10d, REENC_WS_CTRL_MAX_LEN
    ja .proto

.decode_len:
    mov r12, 2                      ; running header offset
    cmp r10d, 126
    je .len_16
    cmp r10d, 127
    je .len_64

    ; 7-bit length
    mov r13, r10
    jmp .check_mask_key

.len_16:
    cmp rsi, 4
    jb .again
    movzx eax, word [rdi + 2]
    xchg al, ah
    cmp eax, 126
    jb .proto                       ; non-canonical 16-bit encoding
    mov r13d, eax
    mov r12, 4
    jmp .check_mask_key

.len_64:
    cmp rsi, 10
    jb .again
    mov rax, [rdi + 2]
    bswap rax
    test rax, rax
    js .proto                       ; RFC 6455 §5.2: MSB bit 63 MUST be 0
    cmp rax, 65536
    jb .proto                       ; non-canonical 64-bit encoding
    mov r13, rax
    mov r12, 10

.check_mask_key:
    mov [r8 + reenc_ws_meta.payload_len], r13
    mov [r8 + reenc_ws_meta.rem_bytes], r13
    mov dword [r8 + reenc_ws_meta.phase], 0
    mov dword [r8 + reenc_ws_meta.mask_key], 0

    cmp byte [r8 + reenc_ws_meta.masked], 0
    je .done
    lea rax, [r12 + 4]
    cmp rsi, rax
    jb .again
    mov eax, [rdi + r12]
    mov [r8 + reenc_ws_meta.mask_key], eax
    add r12, 4

.done:
    mov [r8 + reenc_ws_meta.hdr_len], r12b
    mov rax, r12
    FN_EPILOGUE 0

.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_ws_encode_hdr(rdi=out_buf, rsi=out_cap, rdx=fin, rcx=rsv, r8=opcode,
;                     r9=masked, [rsp+8]=mask_key32, [rsp+16]=payload_len) -> hdr_len/err
; Purpose : Encode a canonical RFC 6455 WebSocket frame header (2..14 bytes).
; Inputs  : rdi = out_buf, rsi = out_cap, dl = fin (0/1), cl = rsv (0..7),
;           r8b = opcode (0..15), r9b = masked (0/1),
;           [rsp+8] = u32 mask_key32, [rsp+16] = u64 payload_len
; Return  : rax = encoded header byte length (2..14), or negative error
; Clobbers: rax, rcx, rdx, r8..r11
; Stack   : FN_PROLOGUE 0 (stack args at [rbp + 64], [rbp + 72])
; ----------------------------------------------------------------------------
reenc_ws_encode_hdr:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12d, [rbp + 64]            ; arg7: mask_key32
    mov r13, [rbp + 72]             ; arg8: payload_len

    test r13, r13
    js .inval                       ; MSB must be 0 per RFC 6455

    ; Control frame sanity
    and r8d, 0x0F
    cmp r8d, WS_OP_CLOSE
    jb .encode_b0
    cmp r13, REENC_WS_CTRL_MAX_LEN
    ja .inval
    test edx, 1
    jz .inval

.encode_b0:
    ; b0 = ((fin & 1) << 7) | ((rsv & 7) << 4) | (opcode & 0x0F)
    and edx, 1
    shl edx, 7
    and ecx, 7
    shl ecx, 4
    or edx, ecx
    or edx, r8d                     ; dl = b0

    ; Determine length field size
    xor r14d, r14d                  ; hdr_len
    cmp r13, 125
    jbe .len_7
    cmp r13, 65535
    jbe .len_16
    mov r14, 10
    mov r15b, 127
    jmp .add_mask_len
.len_7:
    mov r14, 2
    mov r15b, r13b
    jmp .add_mask_len
.len_16:
    mov r14, 4
    mov r15b, 126

.add_mask_len:
    and r9d, 1
    jz .check_cap
    add r14, 4
    or r15b, 0x80                   ; set MASK bit in b1

.check_cap:
    cmp rsi, r14
    jb .overflow

    ; Write b0, b1
    mov [rdi + 0], dl
    mov [rdi + 1], r15b

    ; Write extended length if needed
    cmp r13, 125
    jbe .maybe_mask
    cmp r13, 65535
    jbe .write_16
    mov rax, r13
    bswap rax
    mov [rdi + 2], rax
    mov r10, 10
    jmp .write_mask
.write_16:
    mov eax, r13d
    xchg al, ah
    mov [rdi + 2], ax
    mov r10, 4
    jmp .write_mask
.maybe_mask:
    mov r10, 2

.write_mask:
    test r9d, r9d
    jz .done
    mov [rdi + r10], r12d

.done:
    mov rax, r14
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_ws_sse2_mask(rdi=buf, rsi=len, rdx=mask_key32, rcx=phase) -> new_phase
; Purpose : High-speed in-place RFC 6455 XOR masking/unmasking using SSE2 pxor.
;           Handles arbitrary alignment, phase 0..3 rotation across chunk splits,
;           and guarantees ZERO out-of-bounds reads or writes past [buf, buf+len).
;           Uses only xmm0..xmm1 (volatile on both Win64 and SysV).
; Inputs  : rdi = buffer pointer, rsi = byte length, edx = 32-bit mask key (wire order),
;           ecx = starting phase (0..3)
; Return  : rax = updated phase = (phase + len) & 3
; Clobbers: rax, rcx, rdx, r8..r11, xmm0, xmm1
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_ws_sse2_mask:
    test rsi, rsi
    jz .zero_len
    test rdi, rdi
    jz .zero_len

    and ecx, 3
    mov r10, rcx                    ; save initial phase for return calc
    mov r11, rsi                    ; save total len for return calc

    ; Rotate mask_key32 right by (phase * 8) bits so byte 0 of edx aligns with buf[0]
    shl ecx, 3                      ; bit count: 0, 8, 16, or 24
    ror edx, cl

    ; Compute alignment prologue bytes (0..15) if len >= 32, else jump straight to qword/tail
    cmp rsi, 32
    jb .qword_check

    mov r8, rdi
    neg r8
    and r8, 15                      ; bytes needed to reach 16-byte alignment
    jz .sse2_prep

    sub rsi, r8
.align_loop:
    xor [rdi], dl
    ror edx, 8
    inc rdi
    dec r8
    jnz .align_loop

.sse2_prep:
    ; Broadcast rotated 32-bit mask key across all 16 bytes of xmm0
    movd xmm0, edx
    pshufd xmm0, xmm0, 0

    mov rcx, rsi
    shr rcx, 4                      ; 16-byte block count
    jz .qword_check
    and rsi, 15                     ; remaining bytes after SSE2 loop

.sse2_loop:
    movdqa xmm1, [rdi]
    pxor xmm1, xmm0
    movdqa [rdi], xmm1
    add rdi, 16
    dec rcx
    jnz .sse2_loop

.qword_check:
    cmp rsi, 8
    jb .scalar_tail

    ; Build 64-bit rotated mask key in r8 = edx | (edx << 32)
    mov eax, edx
    mov r8, rax
    shl r8, 32
    or r8, rax

    mov rcx, rsi
    shr rcx, 3
    and rsi, 7
.qword_loop:
    xor [rdi], r8
    add rdi, 8
    dec rcx
    jnz .qword_loop

.scalar_tail:
    test rsi, rsi
    jz .ret_phase
.tail_loop:
    xor [rdi], dl
    ror edx, 8
    inc rdi
    dec rsi
    jnz .tail_loop

.ret_phase:
    lea rax, [r10 + r11]
    and rax, 3
    ret

.zero_len:
    mov rax, rcx
    and rax, 3
    ret
