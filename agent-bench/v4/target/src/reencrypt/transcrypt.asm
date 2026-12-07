; ============================================================================
; reencrypt/transcrypt.asm — Streaming Session A -> Session B Relay Transcryptor
; ============================================================================
; Pipeline (no message is ever buffered whole; every stage is bounded):
;
;   rx_ring (TLS records of Session A)
;      |  reenc_rx_decrypt_record   AEAD open under rx_key (vt_a), unwrap inner
;      v                            plaintext, scrub staging
;   stage_ring (decrypted WebSocket byte stream, bounded)
;      |  _reenc_ws_pump            header parse, unmask (SSE2), UTF-8 DFA,
;      |                            fragmentation rules, control-frame checks
;      v
;   policy hook (redaction / compression toggle)  -> reenc_policy_apply_ws
;      |
;      v
;   outbound WS frame (re-headered, optionally masked, chunked <= 16370 B)
;      |  coalesce_buf (optional) or direct
;      v
;   reenc_tx_seal_record  -> tx_queue + tx_ring under Session B's key (vt_b)
;
; Work buffer regions: R0 = inbound wire / inner plaintext staging,
; R1 = decrypted chunk / sealed wire record, R2 = outbound frame (payload at
; +14 so the header can be written immediately in front of it).
;
; Backpressure contract: a chunk is processed transactionally. If sealing is
; refused (ring over high water, descriptor queue full) the WS parse state is
; restored, the stage ring is untouched and the call returns; calling again
; after a reenc_tx_drain resumes exactly where it stopped.
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern aegis_ring_peek
extern aegis_ring_write
extern aegis_ring_consume
extern reenc_validate_bridge
extern reenc_build_tls_nonce
extern reenc_parse_tls_hdr
extern reenc_unwrap_inner_pt
extern reenc_ws_parse_hdr
extern reenc_ws_encode_hdr
extern reenc_ws_sse2_mask
extern reenc_policy_apply_ws
extern reenc_ws_utf8_validate_step
extern reenc_ws_validate_close
extern reenc_tx_seal_record
extern _reenc_audit_emit

%define WS_FRAME_PAYLOAD_OFF    REENC_WS_MAX_HDR
%define WS_CHUNK_STAGE_MIN      REENC_TLS_MAX_PT        ; stage free space needed per record

section .text
global reenc_iov_init
global reenc_iov_total_len
global reenc_iov_remaining
global reenc_iov_copy_out
global reenc_iov_linearize
global reenc_rx_peek_record
global reenc_rx_decrypt_record
global reenc_next_mask_key
global reenc_relay_send_close
global reenc_relay_flush_coalesced
global reenc_relay_transcrypt_iov
global reenc_relay_step

; ----------------------------------------------------------------------------
; reenc_iov_init(rdi=vec*, rsi=iovs*, rdx=count) -> status
; Purpose : Build a cursor-tracked scatter/gather vector over reenc_iov[count].
; Inputs  : rdi = reenc_iov_vec*, rsi = reenc_iov[count], rdx = count (0..16)
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_OVERFLOW (length sum wraps)
; Clobbers: rax, rcx, rdx, r8, r9
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_iov_init:
    test rdi, rdi
    jz .inval
    cmp rdx, REENC_MAX_IOV
    ja .inval
    test rdx, rdx
    jz .set
    test rsi, rsi
    jz .inval
.set:
    xor eax, eax                    ; running total
    xor ecx, ecx
.sum:
    cmp rcx, rdx
    jae .done
    imul r8, rcx, REENC_IOV_SIZE
    mov r9, [rsi + r8 + reenc_iov.len]
    add rax, r9
    jc .overflow
    inc rcx
    jmp .sum
.done:
    mov [rdi + reenc_iov_vec.iovs], rsi
    mov [rdi + reenc_iov_vec.count], rdx
    mov [rdi + reenc_iov_vec.total_bytes], rax
    mov dword [rdi + reenc_iov_vec.cursor_idx], 0
    mov dword [rdi + reenc_iov_vec.cursor_off], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    ret

; ----------------------------------------------------------------------------
; reenc_iov_total_len(rdi=vec*) -> rax = total bytes in all slices
; Inputs  : rdi = reenc_iov_vec*
; Return  : rax = precomputed total
; Clobbers: rax
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_iov_total_len:
    mov rax, [rdi + reenc_iov_vec.total_bytes]
    ret

; ----------------------------------------------------------------------------
; reenc_iov_remaining(rdi=vec*) -> rax = bytes not yet consumed by copy_out
; Inputs  : rdi = reenc_iov_vec*
; Return  : rax = bytes between the cursor and the end of the vector
; Clobbers: rax, rcx, rdx, rsi, r8
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_iov_remaining:
    xor eax, eax
    mov ecx, [rdi + reenc_iov_vec.cursor_idx]
    mov rsi, [rdi + reenc_iov_vec.iovs]
.loop:
    cmp rcx, [rdi + reenc_iov_vec.count]
    jae .done
    imul r8, rcx, REENC_IOV_SIZE
    add rax, [rsi + r8 + reenc_iov.len]
    inc rcx
    jmp .loop
.done:
    mov edx, [rdi + reenc_iov_vec.cursor_off]
    sub rax, rdx
    ret

; ----------------------------------------------------------------------------
; reenc_iov_copy_out(rdi=vec*, rsi=dst, rdx=max_len) -> rax = bytes copied
; Purpose : Gather up to max_len bytes starting at the cursor into dst, then
;           advance the cursor (a slice boundary is crossed transparently).
; Inputs  : rdi = reenc_iov_vec*, rsi = destination, rdx = maximum bytes
; Return  : rax = bytes copied (0 at end of vector) or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_iov_copy_out:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    xor r15d, r15d                  ; copied
.loop:
    cmp r15, r14
    jae .done
    mov eax, [r12 + reenc_iov_vec.cursor_idx]
    cmp rax, [r12 + reenc_iov_vec.count]
    jae .done
    imul rbx, rax, REENC_IOV_SIZE
    add rbx, [r12 + reenc_iov_vec.iovs]
    mov ecx, [r12 + reenc_iov_vec.cursor_off]
    mov rdx, [rbx + reenc_iov.len]
    sub rdx, rcx                    ; bytes left in this slice
    mov rax, r14
    sub rax, r15
    cmp rdx, rax
    cmova rdx, rax                  ; take = min(slice_left, wanted)
    test rdx, rdx
    jz .advance
    lea rdi, [r13 + r15]
    mov rsi, [rbx + reenc_iov.ptr]
    add rsi, rcx
    mov rbx, rdx
    call aegis_memcpy
    add r15, rbx
    mov eax, [r12 + reenc_iov_vec.cursor_off]
    add rax, rbx
    mov [r12 + reenc_iov_vec.cursor_off], eax
    mov eax, [r12 + reenc_iov_vec.cursor_idx]
    imul rcx, rax, REENC_IOV_SIZE
    add rcx, [r12 + reenc_iov_vec.iovs]
    mov edx, [r12 + reenc_iov_vec.cursor_off]
    cmp rdx, [rcx + reenc_iov.len]
    jb .loop
.advance:
    inc dword [r12 + reenc_iov_vec.cursor_idx]
    mov dword [r12 + reenc_iov_vec.cursor_off], 0
    jmp .loop
.done:
    mov rax, r15
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_iov_linearize(rdi=vec*, rsi=scratch, rdx=cap) -> rax = total_len / err
; Purpose : Rewind the vector and gather every slice into one contiguous buffer.
; Inputs  : rdi = reenc_iov_vec*, rsi = scratch buffer, rdx = capacity
; Return  : rax = total length, AEGIS_ERR_OVERFLOW if cap is too small
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_iov_linearize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov rax, [r12 + reenc_iov_vec.total_bytes]
    cmp rax, rdx
    ja .overflow
    mov dword [r12 + reenc_iov_vec.cursor_idx], 0
    mov dword [r12 + reenc_iov_vec.cursor_off], 0
    mov rdx, rax
    mov rdi, r12
    call reenc_iov_copy_out
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_rx_peek_record(rdi=bridge*) -> rax = wire length of next full record
; Purpose : Inspect rx_ring without consuming; validates the 5-byte header.
; Inputs  : rdi = bridge*
; Return  : rax = 5 + length (> 0) when a complete record is buffered,
;           AEGIS_ERR_AGAIN when more bytes are needed, or a header error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 32 ([0..8) header, [8] ct, [10] ver, [12] len)
; ----------------------------------------------------------------------------
reenc_rx_peek_record:
    FN_PROLOGUE 32
    mov r12, rdi
    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    mov r13, [r12 + reenc_bridge.rx_ring]
    test r13, r13
    jz .bad_state
    cmp qword [r13 + aegis_ring.count], REENC_TLS_HDR_LEN
    jb .again
    mov rdi, r13
    mov rsi, rbp
    mov edx, REENC_TLS_HDR_LEN
    xor ecx, ecx
    call aegis_ring_peek
    mov rdi, rbp
    lea rsi, [rbp + 8]
    lea rdx, [rbp + 10]
    lea rcx, [rbp + 12]
    call reenc_parse_tls_hdr
    test rax, rax
    jnz .ret
    movzx eax, byte [rbp + 8]
    cmp eax, TLS_CT_APPLICATION_DATA
    je .type_ok
    cmp eax, TLS_CT_CHANGE_CIPHER_SPEC
    jne .proto
.type_ok:
    mov eax, [rbp + 12]
    add rax, REENC_TLS_HDR_LEN
    cmp rax, [r13 + aegis_ring.count]
    ja .again
    mov [r12 + reenc_bridge.pending_rx_len], rax
    jmp .ret
.again:
    mov rax, AEGIS_ERR_AGAIN
    jmp .ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; reenc_rx_decrypt_record(rdi=bridge*, rsi=pt_out, rdx=pt_cap, rcx=out_real_ct*)
;                         -> rax = plaintext length / err
; Purpose : Consume exactly one TLS 1.3 record from rx_ring: AEAD-open it under
;           rx_key (Session A vtable), strip TLSInnerPlaintext padding, copy the
;           payload to pt_out and scrub every temporary holding plaintext. A
;           legacy ChangeCipherSpec record is skipped (returns 0, real ct 20).
;           Nothing is consumed and rx_key.seq is unchanged on any failure
;           except authentication failure, which poisons the bridge (ERROR).
; Inputs  : rdi = bridge*, rsi = plaintext destination, rdx = its capacity,
;           rcx = u8* receiving the real content type (optional)
; Return  : rax = payload bytes (>= 0), AEGIS_ERR_AGAIN, AEGIS_ERR_BAD_MAC,
;           AEGIS_ERR_PROTOCOL, AEGIS_ERR_OVERFLOW, AEGIS_ERR_SEQ_LIMIT, ...
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 64 ([0..16) nonce, [16] wire_len, [24] real_ct,
;                            [32] pt_len, [40] status, [48] inner_len)
; ----------------------------------------------------------------------------
reenc_rx_decrypt_record:
    FN_PROLOGUE 64
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov qword [rbp + 24], 0

    call reenc_rx_peek_record
    test rax, rax
    js .ret
    mov [rbp + 16], rax
    mov rbx, [r12 + reenc_bridge.work_buf]
    test rbx, rbx
    jz .bad_state
    cmp qword [r12 + reenc_bridge.work_cap], REENC_TLS_MIN_WORK_CAP
    jb .bad_state

    ; Pull the whole record into R0
    mov rdi, [r12 + reenc_bridge.rx_ring]
    mov rsi, rbx
    mov rdx, [rbp + 16]
    xor ecx, ecx
    call aegis_ring_peek

    cmp byte [rbx], TLS_CT_CHANGE_CIPHER_SPEC
    jne .encrypted
    ; Legacy ChangeCipherSpec (RFC 8446 appendix D.4): exactly 0x01, then dropped
    cmp qword [rbp + 16], (REENC_TLS_HDR_LEN + 1)
    jne .proto
    cmp byte [rbx + REENC_TLS_HDR_LEN], 1
    jne .proto
    mov qword [rbp + 24], TLS_CT_CHANGE_CIPHER_SPEC
    mov qword [rbp + 32], 0
    jmp .consume

.encrypted:
    mov rax, [rbp + 16]
    sub rax, REENC_TLS_HDR_LEN
    cmp rax, (REENC_TLS_TAG_LEN + 1)
    jb .proto                       ; no room for content type byte
    sub rax, REENC_TLS_TAG_LEN
    mov [rbp + 48], rax             ; inner length (ciphertext without tag)

    lea rsi, [r12 + reenc_bridge.rx_key]
    mov rcx, [rsi + aegis_key_material.seq_limit]
    test rcx, rcx
    jz .seq_ok
    cmp [rsi + aegis_key_material.seq], rcx
    jae .seq_limit
.seq_ok:
    mov rax, [r12 + reenc_bridge.aead_vt_a]
    test rax, rax
    jz .bad_state
    cmp qword [rax + aegis_aead_vtable.open], 0
    je .bad_state

    mov rdi, rsi
    mov rsi, [rsi + aegis_key_material.seq]
    mov rdx, rbp
    call reenc_build_tls_nonce

    mov rax, [r12 + reenc_bridge.aead_vt_a]
    mov rax, [rax + aegis_aead_vtable.open]
    lea rdi, [r12 + reenc_bridge.rx_key]
    mov rsi, rbp                    ; nonce12
    mov rdx, rbx                    ; aad = header
    mov ecx, REENC_TLS_HDR_LEN
    lea r8, [rbx + REENC_TLS_HDR_LEN]
    mov r9, [rbp + 48]
    lea r10, [r8 + r9]              ; tag16
    lea r11, [rbx + REENC_WORK_REGION]
    push r11                        ; arg8: pt_out (R1)
    push r10                        ; arg7: tag16
    call rax
    add rsp, 16
    mov [rbp + 40], rax

    mov rdi, rbp
    mov esi, 16
    call aegis_zeroize              ; scrub nonce
    mov rax, [rbp + 40]
    test rax, rax
    jnz .auth_fail

    lea rbx, [rbx + REENC_WORK_REGION]
    mov rdi, rbx
    mov rsi, [rbp + 48]
    lea rdx, [rbp + 24]
    lea rcx, [rbp + 32]
    call reenc_unwrap_inner_pt
    test rax, rax
    jnz .inner_fail
    mov rax, [rbp + 32]
    cmp rax, r14
    ja .no_room
    test rax, rax
    jz .scrub_inner
    test r13, r13
    jz .no_room
    mov rdi, r13
    mov rsi, rbx
    mov rdx, rax
    call aegis_memcpy
.scrub_inner:
    mov rdi, rbx
    mov rsi, [rbp + 48]
    call aegis_zeroize
    ; Also scrub the ciphertext copy in R0
    mov rdi, [r12 + reenc_bridge.work_buf]
    mov rsi, [rbp + 16]
    call aegis_zeroize

    inc qword [r12 + reenc_bridge.rx_key + aegis_key_material.seq]
    mov rax, [rbp + 32]
    add [r12 + reenc_bridge.rx_key + aegis_key_material.bytes_used], rax
    add [r12 + reenc_bridge.stats + reenc_stats.bytes_in_pt], rax
    inc qword [r12 + reenc_bridge.stats + reenc_stats.records_in]

.consume:
    mov rdi, [r12 + reenc_bridge.rx_ring]
    mov rsi, [rbp + 16]
    call aegis_ring_consume
    mov rax, [rbp + 16]
    add [r12 + reenc_bridge.stats + reenc_stats.bytes_in_ct], rax
    mov qword [r12 + reenc_bridge.pending_rx_len], 0
    test r15, r15
    jz .ret_len
    mov rax, [rbp + 24]
    mov [r15], al
.ret_len:
    mov rax, [rbp + 32]
    jmp .ret

.auth_fail:
    mov rdi, [r12 + reenc_bridge.work_buf]
    mov rsi, [rbp + 16]
    call aegis_zeroize
    mov qword [r12 + reenc_bridge.last_err], AEGIS_ERR_BAD_MAC
    mov qword [r12 + reenc_bridge.last_err_locus], 0x5258          ; 'RX'
    mov dword [r12 + reenc_bridge.state], REENC_STATE_ERROR
    mov rax, AEGIS_ERR_BAD_MAC
    jmp .ret
.inner_fail:
    mov [rbp + 40], rax
    mov rdi, rbx
    mov rsi, [rbp + 48]
    call aegis_zeroize
    mov rax, [rbp + 40]
    jmp .ret
.no_room:
    mov rdi, rbx
    mov rsi, [rbp + 48]
    call aegis_zeroize
    mov rax, AEGIS_ERR_OVERFLOW
    jmp .ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    jmp .ret
.seq_limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; reenc_next_mask_key(rdi=bridge*) -> eax = 32-bit outbound masking key
; Purpose : Produce a non-zero WS masking key for Session B frames: from the
;           caller RNG callback when bound, otherwise from a deterministic
;           integer mixer over (out_mask_seed, out_mask_seq).
; Inputs  : rdi = bridge*
; Return  : eax = key (never 0)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 16
; ----------------------------------------------------------------------------
reenc_next_mask_key:
    FN_PROLOGUE 16
    mov r12, rdi
    mov rax, [r12 + reenc_bridge.env_cbs]
    test rax, rax
    jz .mix
    mov r13, [rax + aegis_env_cbs.rng_fill]
    test r13, r13
    jz .mix
    mov dword [rbp], 0
    mov rdi, [rax + aegis_env_cbs.rng_ctx]
    mov rsi, rbp
    mov edx, 4
    call r13
    test rax, rax
    jnz .mix
    mov eax, [rbp]
    test eax, eax
    jnz .ret
.mix:
    mov rax, [r12 + reenc_bridge.out_mask_seq]
    inc qword [r12 + reenc_bridge.out_mask_seq]
    mov ecx, 0x9E3779B1
    imul eax, ecx
    xor eax, [r12 + reenc_bridge.out_mask_seed]
    mov ecx, eax
    shr ecx, 16
    xor eax, ecx
    imul eax, eax, 0x85EBCA6B
    mov ecx, eax
    shr ecx, 13
    xor eax, ecx
    imul eax, eax, 0xC2B2AE35
    mov ecx, eax
    shr ecx, 16
    xor eax, ecx
    test eax, eax
    jnz .ret
    mov eax, 1
.ret:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; reenc_relay_flush_coalesced(rdi=bridge*) -> rax = wire_len / 0 / err
; Purpose : Seal the pending coalesce buffer (several small WS frames) as a
;           single outbound TLS record. On refusal the buffer is kept intact.
; Inputs  : rdi = bridge*
; Return  : rax = wire bytes appended (0 if nothing was pending) or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_relay_flush_coalesced:
    FN_PROLOGUE 0
    mov r12, rdi
    cmp qword [r12 + reenc_bridge.coalesce_len], 0
    je .zero
    mov rsi, [r12 + reenc_bridge.coalesce_buf]
    test rsi, rsi
    jz .zero
    mov rdx, [r12 + reenc_bridge.coalesce_len]
    mov ecx, TLS_CT_APPLICATION_DATA
    xor r8d, r8d
    call reenc_tx_seal_record
    test rax, rax
    js .ret
    mov qword [r12 + reenc_bridge.coalesce_len], 0
    jmp .ret
.zero:
    xor eax, eax
.ret:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _reenc_emit_frame(rdi=bridge*, rsi=fin, rdx=rsv, rcx=opcode, r8=payload_len) -> status
; Purpose : Wrap the payload already placed at R2 + 14 into a WebSocket frame
;           (header written immediately in front, SSE2 masking when the bridge
;           is configured for masked output) and hand it to the TX path, either
;           directly as one TLS record or into the coalesce buffer.
; Inputs  : rdi = bridge*, esi = FIN, edx = RSV bits, ecx = opcode,
;           r8 = payload length (<= 16370)
; Return  : rax = AEGIS_OK or negative error; no state changes on failure
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 64 ([0..16) hdr, [16] key, [24] hdr_len, [32] fin,
;                            [40] rsv, [48] opcode, [56] frame_len)
; ----------------------------------------------------------------------------
_reenc_emit_frame:
    FN_PROLOGUE 64
    mov r12, rdi
    mov r13, r8
    and esi, 1
    mov [rbp + 32], rsi
    and edx, 7
    mov [rbp + 40], rdx
    and ecx, 0x0F
    mov [rbp + 48], rcx
    mov qword [rbp + 16], 0

    xor r9d, r9d
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_OUTBOUND_MASKED
    jz .encode
    mov r9d, 1
    mov rdi, r12
    call reenc_next_mask_key
    mov [rbp + 16], rax
    mov r9d, 1
.encode:
    mov rdi, rbp
    mov esi, 16
    mov rdx, [rbp + 32]
    mov rcx, [rbp + 40]
    mov r8, [rbp + 48]
    push r13                        ; arg8: payload_len
    push qword [rbp + 16]           ; arg7: mask key
    call reenc_ws_encode_hdr
    add rsp, 16
    test rax, rax
    js .ret
    mov [rbp + 24], rax

    ; frame start = R2 + 14 - hdr_len
    mov rbx, [r12 + reenc_bridge.work_buf]
    add rbx, (2 * REENC_WORK_REGION + WS_FRAME_PAYLOAD_OFF)
    mov rdi, rbx
    sub rdi, rax
    mov rsi, rbp
    mov rdx, rax
    call aegis_memcpy

    cmp qword [rbp + 16], 0
    je .assembled
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_OUTBOUND_MASKED
    jz .assembled
    mov rdi, rbx
    mov rsi, r13
    mov rdx, [rbp + 16]
    xor ecx, ecx
    call reenc_ws_sse2_mask
    mov rax, [rbp + 16]
    mov [r12 + reenc_bridge.tx_ws + reenc_ws_meta.out_mask_key], eax
.assembled:
    mov rax, [rbp + 24]
    mov r14, rbx
    sub r14, rax                    ; frame start
    add rax, r13
    mov [rbp + 56], rax             ; frame length

    ; ---- sink: coalesce buffer or direct seal
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_COALESCE_RECORDS
    jz .direct
    mov rcx, [r12 + reenc_bridge.coalesce_buf]
    test rcx, rcx
    jz .direct
    mov rdx, [r12 + reenc_bridge.coalesce_cap]
    cmp rdx, REENC_TLS_MAX_PT
    jbe .lim_ok
    mov edx, REENC_TLS_MAX_PT
.lim_ok:
    cmp rax, rdx
    ja .direct                      ; too big to ever share a record
    add rax, [r12 + reenc_bridge.coalesce_len]
    cmp rax, rdx
    jbe .append
    mov rdi, r12
    call reenc_relay_flush_coalesced
    test rax, rax
    js .ret
.append:
    mov rdi, [r12 + reenc_bridge.coalesce_buf]
    add rdi, [r12 + reenc_bridge.coalesce_len]
    mov rsi, r14
    mov rdx, [rbp + 56]
    call aegis_memcpy
    mov rax, [rbp + 56]
    add [r12 + reenc_bridge.coalesce_len], rax
    jmp .counted

.direct:
    mov rdi, r12
    call reenc_relay_flush_coalesced   ; keep strict stream order
    test rax, rax
    js .ret
    mov rdi, r12
    mov rsi, r14
    mov rdx, [rbp + 56]
    mov ecx, TLS_CT_APPLICATION_DATA
    xor r8d, r8d
    call reenc_tx_seal_record
    test rax, rax
    js .ret
.counted:
    inc qword [r12 + reenc_bridge.stats + reenc_stats.ws_frames_out]
    xor eax, eax
.ret:
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; reenc_relay_send_close(rdi=bridge*, rsi=close_code) -> status
; Purpose : Emit a WebSocket Close frame (fin=1, opcode 8, 2-byte status code)
;           on Session B.
; Inputs  : rdi = bridge*, esi = RFC 6455 close code
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_relay_send_close:
    FN_PROLOGUE 0
    mov r12, rdi
    mov rax, [r12 + reenc_bridge.work_buf]
    test rax, rax
    jz .bad_state
    add rax, (2 * REENC_WORK_REGION + WS_FRAME_PAYLOAD_OFF)
    mov ecx, esi
    xchg cl, ch
    mov [rax], cx
    mov rdi, r12
    mov esi, 1
    xor edx, edx
    mov ecx, WS_OP_CLOSE
    mov r8d, 2
    call _reenc_emit_frame
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _reenc_emit_chunk(rdi=bridge*, rsi=meta*, rdx=in_ptr, rcx=in_len, r8=is_ctrl) -> status
; Purpose : Run one payload chunk through the policy hook and emit it as one
;           outbound WebSocket frame described by meta (fin/rsv/opcode).
; Inputs  : rdi = bridge*, rsi = scratch reenc_ws_meta (rsv may be toggled by
;           the compression hook), rdx = unmasked chunk, rcx = length,
;           r8 = 1 for control frames (policy hook skipped)
; Return  : rax = 0 emitted, 1 dropped by policy, AEGIS_ERR_CLOSED when policy
;           demanded Close (a 1008 Close was sent), or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 32 ([0] out_len, [8] action)
; ----------------------------------------------------------------------------
_reenc_emit_chunk:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, [r12 + reenc_bridge.work_buf]
    add rbx, (2 * REENC_WORK_REGION + WS_FRAME_PAYLOAD_OFF)
    test r8, r8
    jnz .ctrl

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, rbx
    mov r9, (REENC_WORK_REGION - WS_FRAME_PAYLOAD_OFF)
    lea rax, [rbp + 0]
    sub rsp, 8                      ; keep rsp 16-byte aligned at the call
    push rax                        ; [rsp+8] on entry = out_len*
    call reenc_policy_apply_ws
    add rsp, 16
    test rax, rax
    js .ret
    cmp rax, REENC_POL_DROP
    je .dropped
    cmp rax, REENC_POL_CLOSE
    je .policy_close
    jmp .emit
.ctrl:
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call aegis_memcpy
    mov [rbp + 0], r15
.emit:
    mov rdi, r12
    movzx esi, byte [r13 + reenc_ws_meta.fin]
    movzx edx, byte [r13 + reenc_ws_meta.rsv]
    movzx ecx, byte [r13 + reenc_ws_meta.opcode]
    mov r8, [rbp + 0]
    call _reenc_emit_frame
    jmp .ret
.dropped:
    mov eax, 1
    jmp .ret
.policy_close:
    mov rdi, r12
    mov esi, WS_CLOSE_POLICY_VIOLATION
    call reenc_relay_send_close
    or qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    mov dword [r12 + reenc_bridge.state], REENC_STATE_DRAINING
    mov rax, AEGIS_ERR_CLOSED
.ret:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; reenc_relay_transcrypt_iov(rdi=bridge*, rsi=iov_vec*, rdx=ws_meta*, rcx=out_flush*)
;                            -> rax = payload bytes forwarded / err
; Purpose : Zero-copy-style relay of one logical WebSocket frame supplied as a
;           scatter/gather vector of already-unmasked payload slices. Re-frames
;           it for Session B (header rewrite, optional masking, policy hook) and
;           splits it across as many outbound frames/TLS records as needed so
;           that no record exceeds 16 KiB: the first chunk keeps the opcode and
;           RSV bits, later chunks are continuation frames, FIN is set only on
;           the last chunk when ws_meta.fin = 1.
; Inputs  : rdi = bridge*, rsi = reenc_iov_vec* (cursor at start), rdx = ws_meta*
;           (fin, rsv, opcode used), rcx = u64* set to 1 when coalesced bytes
;           are still pending (call reenc_relay_flush_coalesced), may be NULL
; Return  : rax = payload bytes forwarded or negative error. Splitting is not
;           transactional: callers needing resumability use reenc_relay_step.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 96 ([0..64) meta copy, [64] remaining, [72] first,
;                            [80] forwarded, [88] out_flush*)
; ----------------------------------------------------------------------------
reenc_relay_transcrypt_iov:
    FN_PROLOGUE 96
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov [rbp + 88], rcx
    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    test r13, r13
    jz .inval
    test r14, r14
    jz .inval
    mov rax, [r12 + reenc_bridge.work_buf]
    test rax, rax
    jz .bad_state

    mov rdi, rbp
    mov rsi, r14
    mov edx, REENC_WS_META_SIZE
    call aegis_memcpy

    mov rdi, r13
    call reenc_iov_remaining
    mov [rbp + 64], rax
    mov qword [rbp + 72], 1
    mov qword [rbp + 80], 0

    cmp byte [rbp + reenc_ws_meta.opcode], WS_OP_CLOSE
    jae .control
    cmp rax, REENC_MAX_CHUNK
    jbe .loop
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_SPLIT_16K
    jz .too_large
    jmp .loop
.control:
    cmp rax, REENC_WS_CTRL_MAX_LEN
    ja .proto

.loop:
    mov rbx, [rbp + 64]
    cmp rbx, REENC_MAX_CHUNK
    jbe .have_n
    mov ebx, REENC_MAX_CHUNK
.have_n:
    mov rsi, [r12 + reenc_bridge.work_buf]
    add rsi, REENC_WORK_REGION
    mov rdi, r13
    mov rdx, rbx
    call reenc_iov_copy_out
    cmp rax, rbx
    jne .inval

    ; Frame header fields for this chunk
    mov cl, [r14 + reenc_ws_meta.fin]
    cmp rbx, [rbp + 64]
    je .last
    xor ecx, ecx                    ; non-final chunk: FIN = 0
.last:
    mov [rbp + reenc_ws_meta.fin], cl
    cmp qword [rbp + 72], 0
    jne .first
    mov byte [rbp + reenc_ws_meta.opcode], WS_OP_CONT
    mov byte [rbp + reenc_ws_meta.rsv], 0
    jmp .emit
.first:
    mov al, [r14 + reenc_ws_meta.opcode]
    mov [rbp + reenc_ws_meta.opcode], al
    mov al, [r14 + reenc_ws_meta.rsv]
    mov [rbp + reenc_ws_meta.rsv], al
.emit:
    xor r8d, r8d
    cmp byte [rbp + reenc_ws_meta.opcode], WS_OP_CLOSE
    jb .not_ctrl
    mov r8d, 1
.not_ctrl:
    mov rdi, r12
    mov rsi, rbp
    mov rdx, [r12 + reenc_bridge.work_buf]
    add rdx, REENC_WORK_REGION
    mov rcx, rbx
    call _reenc_emit_chunk
    test rax, rax
    js .ret
    add [rbp + 80], rbx
    sub [rbp + 64], rbx
    mov qword [rbp + 72], 0
    cmp qword [rbp + 64], 0
    jne .loop

    mov rcx, [rbp + 88]
    test rcx, rcx
    jz .done
    xor eax, eax
    cmp qword [r12 + reenc_bridge.coalesce_len], 0
    setne al
    mov [rcx], rax
.done:
    mov rax, [rbp + 80]
    jmp .ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    jmp .ret
.too_large:
    mov rax, AEGIS_ERR_TOO_LARGE
    jmp .ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
.ret:
    FN_EPILOGUE 96

; ----------------------------------------------------------------------------
; _reenc_fail_close(rdi=bridge*, rsi=err) -> rax = err
; Purpose : Fatal-error exit for the relay: record the error, mark the bridge
;           ERROR and make a best-effort attempt to tell Session B's peer with
;           a Close frame (1007 invalid UTF-8, 1009 too big, 1002 other
;           protocol errors, 1011 anything else).
; Inputs  : rdi = bridge*, rsi = negative AEGIS_ERR_*
; Return  : rax = rsi (the error code)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
_reenc_fail_close:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov [r12 + reenc_bridge.last_err], r13
    mov qword [r12 + reenc_bridge.last_err_locus], 0x5753        ; 'WS'
    mov esi, WS_CLOSE_INTERNAL_ERR
    cmp r13, AEGIS_ERR_UTF8
    jne .not_utf8
    mov esi, WS_CLOSE_INVALID_UTF8
    jmp .send
.not_utf8:
    cmp r13, AEGIS_ERR_TOO_LARGE
    jne .not_big
    mov esi, WS_CLOSE_MSG_TOO_BIG
    jmp .send
.not_big:
    cmp r13, AEGIS_ERR_PROTOCOL
    jne .send
    mov esi, WS_CLOSE_PROTOCOL_ERR
.send:
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    jnz .mark
    mov rdi, r12
    call reenc_relay_send_close
    or qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
.mark:
    mov dword [r12 + reenc_bridge.state], REENC_STATE_ERROR
    mov rax, r13
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _reenc_ws_pump(rdi=bridge*) -> rax = frames forwarded, rdx = status
; Purpose : Drive the WebSocket state machine over stage_ring until it runs
;           dry, a Close frame is relayed, Session B refuses more data
;           (rdx = AEGIS_ERR_BACKPRESSURE, state rolled back to the last chunk
;           boundary) or a fatal violation occurs (rdx = negative error and the
;           bridge is moved to ERROR with a Close frame sent to Session B).
; Inputs  : rdi = bridge*
; Return  : rax = inbound WS frames completed during this call,
;           rdx = 0 or negative status
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 160 ([0..64) saved meta, [64..128) emit meta,
;                            [128..144) header peek buffer, [144] status,
;                            [152] final-chunk flag)
; ----------------------------------------------------------------------------
_reenc_ws_pump:
    FN_PROLOGUE 160
    mov r12, rdi
    lea r13, [r12 + reenc_bridge.rx_ws]
    mov r14, [r12 + reenc_bridge.stage_ring]
    xor r15d, r15d                  ; frames completed
    mov qword [rbp + 144], 0
    test r14, r14
    jz .done
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    jnz .done

.loop:
    cmp byte [r13 + reenc_ws_meta.stream_state], REENC_WS_STREAMING_PAYLOAD
    je .stream

    ; ---------------- IDLE: parse a frame header ----------------
    mov rax, [r14 + aegis_ring.count]
    cmp rax, 2
    jb .done
    mov edx, REENC_WS_MAX_HDR
    cmp rax, rdx
    cmovb rdx, rax
    mov rdi, r14
    lea rsi, [rbp + 128]
    xor ecx, ecx
    call aegis_ring_peek

    lea rdi, [rbp + 128]
    mov rsi, rax
    xor edx, edx
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_INBOUND_MASKED
    setnz dl
    xor ecx, ecx
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_ALLOW_RSV1
    setnz cl
    mov r8, r13
    call reenc_ws_parse_hdr
    cmp rax, AEGIS_ERR_AGAIN
    je .done
    test rax, rax
    js .fatal
    mov rbx, rax                    ; header length

    ; Message/fragment sequencing rules
    movzx eax, byte [r13 + reenc_ws_meta.opcode]
    cmp eax, WS_OP_CLOSE
    jae .hdr_ok
    cmp eax, WS_OP_CONT
    jne .new_msg
    cmp byte [r13 + reenc_ws_meta.in_frag], 0
    je .proto
    jmp .hdr_ok
.new_msg:
    cmp byte [r13 + reenc_ws_meta.in_frag], 0
    jne .proto
    mov [r13 + reenc_ws_meta.msg_opcode], al
    mov qword [r13 + reenc_ws_meta.msg_bytes], 0
    mov dword [r13 + reenc_ws_meta.utf8_state], REENC_UTF8_ACCEPT
    mov dword [r13 + reenc_ws_meta.utf8_active], 0
    cmp eax, WS_OP_TEXT
    jne .hdr_ok
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_STRICT_WS_UTF8
    jz .hdr_ok
    test byte [r13 + reenc_ws_meta.rsv], 4
    jnz .hdr_ok                     ; RSV1 = compressed: UTF-8 applies after inflate
    mov dword [r13 + reenc_ws_meta.utf8_active], 1
.hdr_ok:
    movzx eax, byte [r13 + reenc_ws_meta.opcode]
    cmp eax, WS_OP_CLOSE
    jae .consume_hdr
    cmp byte [r13 + reenc_ws_meta.fin], 0
    jne .consume_hdr
    mov byte [r13 + reenc_ws_meta.in_frag], 1
.consume_hdr:
    mov rdi, r14
    mov rsi, rbx
    call aegis_ring_consume
    mov qword [r13 + reenc_ws_meta.reserved], 0
    mov byte [r13 + reenc_ws_meta.stream_state], REENC_WS_STREAMING_PAYLOAD

    ; ---------------- STREAMING: relay one chunk ----------------
.stream:
    mov rbx, [r13 + reenc_ws_meta.rem_bytes]
    mov rax, [r14 + aegis_ring.count]
    movzx ecx, byte [r13 + reenc_ws_meta.opcode]
    cmp ecx, WS_OP_CLOSE
    jae .ctrl_len
    mov rdx, rbx
    cmp rdx, rax
    cmova rdx, rax
    mov esi, REENC_MAX_CHUNK
    cmp rdx, rsi
    cmova rdx, rsi
    mov rbx, rdx                    ; n
    mov rdx, [r13 + reenc_ws_meta.rem_bytes]
    test rbx, rbx
    jnz .have_n
    test rdx, rdx
    jnz .done                       ; need more payload bytes
    cmp qword [r13 + reenc_ws_meta.reserved], 0
    jne .done                       ; nothing left of this frame
    jmp .have_n
.ctrl_len:
    cmp rax, rbx
    jb .done                        ; control payload must arrive complete
.have_n:
    ; Save parse state (rolled back if Session B refuses the chunk)
    mov rdi, rbp
    mov rsi, r13
    mov edx, REENC_WS_META_SIZE
    call aegis_memcpy

    mov r8, [r12 + reenc_bridge.work_buf]
    add r8, REENC_WORK_REGION       ; R1
    test rbx, rbx
    jz .have_chunk
    mov rdi, r14
    mov rsi, r8
    mov rdx, rbx
    xor ecx, ecx
    call aegis_ring_peek
    cmp byte [r13 + reenc_ws_meta.masked], 0
    je .unmasked
    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, REENC_WORK_REGION
    mov rsi, rbx
    mov edx, [r13 + reenc_ws_meta.mask_key]
    mov ecx, [r13 + reenc_ws_meta.phase]
    call reenc_ws_sse2_mask
    mov [r13 + reenc_ws_meta.phase], eax
.unmasked:
    cmp dword [r13 + reenc_ws_meta.utf8_active], 0
    je .have_chunk
    movzx eax, byte [r13 + reenc_ws_meta.opcode]
    cmp eax, WS_OP_CLOSE
    jae .have_chunk
    lea rdi, [r13 + reenc_ws_meta.utf8_state]
    mov rsi, [r12 + reenc_bridge.work_buf]
    add rsi, REENC_WORK_REGION
    mov rdx, rbx
    call reenc_ws_utf8_validate_step
    test rax, rax
    jnz .fatal

.have_chunk:
    ; final chunk of this frame?
    xor r9d, r9d
    cmp rbx, [r13 + reenc_ws_meta.rem_bytes]
    jne .not_final
    mov r9d, 1
    cmp byte [r13 + reenc_ws_meta.opcode], WS_OP_CLOSE
    jae .not_final_utf8
    cmp byte [r13 + reenc_ws_meta.fin], 0
    je .not_final_utf8
    cmp dword [r13 + reenc_ws_meta.utf8_active], 0
    je .not_final_utf8
    cmp dword [r13 + reenc_ws_meta.utf8_state], REENC_UTF8_ACCEPT
    jne .utf8_incomplete
.not_final_utf8:
.not_final:
    mov [rbp + 152], r9

    cmp byte [r13 + reenc_ws_meta.opcode], WS_OP_CLOSE
    jne .build_emit_meta
    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, REENC_WORK_REGION
    mov rsi, rbx
    call reenc_ws_validate_close
    test rax, rax
    jnz .fatal

.build_emit_meta:
    lea rdi, [rbp + 64]
    mov rsi, r13
    mov edx, REENC_WS_META_SIZE
    call aegis_memcpy
    cmp qword [rbp + 152], 0
    jne .fin_decided
    mov byte [rbp + 64 + reenc_ws_meta.fin], 0
.fin_decided:
    cmp qword [r13 + reenc_ws_meta.reserved], 0
    je .first_chunk
    mov byte [rbp + 64 + reenc_ws_meta.opcode], WS_OP_CONT
    mov byte [rbp + 64 + reenc_ws_meta.rsv], 0
.first_chunk:
    ; control frames may be dropped when not relayed
    movzx eax, byte [r13 + reenc_ws_meta.opcode]
    cmp eax, WS_OP_CLOSE
    jb .do_emit
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_PASS_CTRL_FRAMES
    jz .emitted
.do_emit:
    xor r8d, r8d
    cmp eax, WS_OP_CLOSE
    setae r8b
    mov rdi, r12
    lea rsi, [rbp + 64]
    mov rdx, [r12 + reenc_bridge.work_buf]
    add rdx, REENC_WORK_REGION
    mov rcx, rbx
    call _reenc_emit_chunk
    cmp rax, AEGIS_ERR_BACKPRESSURE
    je .stall
    cmp rax, AEGIS_ERR_AGAIN
    je .stall
    cmp rax, AEGIS_ERR_CLOSED
    je .policy_closed
    test rax, rax
    js .fatal

.emitted:
    ; Commit the chunk
    mov rdi, r14
    mov rsi, rbx
    call aegis_ring_consume
    sub [r13 + reenc_ws_meta.rem_bytes], rbx
    add [r13 + reenc_ws_meta.msg_bytes], rbx
    inc qword [r13 + reenc_ws_meta.reserved]
    cmp qword [r13 + reenc_ws_meta.rem_bytes], 0
    jne .loop

    ; Frame complete
    inc qword [r12 + reenc_bridge.stats + reenc_stats.ws_frames_in]
    inc r15
    mov byte [r13 + reenc_ws_meta.stream_state], REENC_WS_IDLE
    mov qword [r13 + reenc_ws_meta.reserved], 0
    movzx eax, byte [r13 + reenc_ws_meta.opcode]
    cmp eax, WS_OP_CLOSE
    jae .ctrl_done
    cmp byte [r13 + reenc_ws_meta.fin], 0
    je .loop
    mov byte [r13 + reenc_ws_meta.in_frag], 0
    mov dword [r13 + reenc_ws_meta.utf8_active], 0
    jmp .loop
.ctrl_done:
    inc qword [r12 + reenc_bridge.stats + reenc_stats.ws_ctrl_frames]
    cmp eax, WS_OP_CLOSE
    jne .loop
    or qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    mov dword [r12 + reenc_bridge.state], REENC_STATE_DRAINING
    jmp .done

.stall:
    mov rdi, r13
    mov rsi, rbp
    mov edx, REENC_WS_META_SIZE
    call aegis_memcpy
    mov qword [rbp + 144], AEGIS_ERR_BACKPRESSURE
    jmp .done
.policy_closed:
    mov qword [rbp + 144], AEGIS_ERR_CLOSED
    jmp .done
.utf8_incomplete:
    mov rax, AEGIS_ERR_UTF8
    jmp .fatal
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
.fatal:
    mov rdi, r12
    mov rsi, rax
    call _reenc_fail_close
    mov [rbp + 144], rax
.done:
    mov rax, r15
    mov rdx, [rbp + 144]
    ; Status only carries errors; a clean exit leaves rdx = 0
    cmp rdx, 0
    jge .clear
    jmp .out
.clear:
    xor edx, edx
.out:
    FN_EPILOGUE 160

; ----------------------------------------------------------------------------
; _reenc_rx_handshake(rdi=bridge*, rsi=ptr, rdx=len) -> void
; Purpose : Inspect a decrypted handshake record from Session A. A KeyUpdate
;           (type 24, request 0/1) latches REENC_FLAG_RX_REKEY_PENDING so the
;           caller advances rx_key with reenc_epoch_rx_key_update; every other
;           post-handshake message (NewSessionTicket, ...) is ignored.
; Inputs  : rdi = bridge*, rsi = plaintext, rdx = length
; Return  : none
; Clobbers: rax, rcx
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
_reenc_rx_handshake:
    cmp rdx, 5
    jb .ret
    cmp byte [rsi], 24
    jne .ret
    cmp byte [rsi + 3], 1
    jne .ret
    cmp byte [rsi + 4], 1
    ja .ret
    or qword [rdi + reenc_bridge.flags], REENC_FLAG_RX_REKEY_PENDING
.ret:
    ret

; ----------------------------------------------------------------------------
; reenc_relay_step(rdi=bridge*, rsi=max_records) -> rax = frames_relayed / err
; Purpose : One scheduling quantum of the streaming relay: decrypt up to
;           max_records inbound TLS records from Session A, run the WebSocket
;           state machine over the bounded stage ring, and seal the re-framed
;           output under Session B's key. Stops early when the stage ring is
;           full, Session A rekeys (REENC_FLAG_RX_REKEY_PENDING), a Close is
;           relayed, or Session B pushes back.
; Inputs  : rdi = bridge*, rsi = maximum inbound records to consume (0 = unlimited)
; Return  : rax = inbound WebSocket frames fully relayed (>= 0), or negative:
;           AEGIS_ERR_BACKPRESSURE (nothing could be sealed; drain and retry),
;           AEGIS_ERR_CLOSED, AEGIS_ERR_BAD_MAC, AEGIS_ERR_PROTOCOL, ...
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 32 ([0] frames, [8] records, [16] real_ct, [24] status)
; ----------------------------------------------------------------------------
reenc_relay_step:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rsi
    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    cmp qword [r12 + reenc_bridge.stage_ring], 0
    je .bad_state
    cmp qword [r12 + reenc_bridge.rx_ring], 0
    je .bad_state
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    jnz .closed
    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0
    mov qword [rbp + 24], 0

.again:
    mov rdi, r12
    call _reenc_ws_pump
    add [rbp + 0], rax
    test rdx, rdx
    js .pump_status
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    jnz .finish
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_RX_REKEY_PENDING
    jnz .finish
    test r13, r13
    jz .pull
    cmp [rbp + 8], r13
    jae .finish
.pull:
    mov rax, [r12 + reenc_bridge.stage_ring]
    mov rcx, [rax + aegis_ring.cap]
    sub rcx, [rax + aegis_ring.count]
    cmp rcx, WS_CHUNK_STAGE_MIN
    jb .finish

    mov rdi, r12
    mov rsi, [r12 + reenc_bridge.work_buf]
    add rsi, (2 * REENC_WORK_REGION)
    mov edx, REENC_WORK_REGION
    lea rcx, [rbp + 16]
    mov qword [rbp + 16], 0
    call reenc_rx_decrypt_record
    cmp rax, AEGIS_ERR_AGAIN
    je .finish
    test rax, rax
    js .rx_fail
    inc qword [rbp + 8]
    mov r14, rax                    ; plaintext length
    mov rsi, [r12 + reenc_bridge.work_buf]
    add rsi, (2 * REENC_WORK_REGION)
    mov rax, [rbp + 16]
    cmp eax, TLS_CT_APPLICATION_DATA
    je .app_data
    cmp eax, TLS_CT_CHANGE_CIPHER_SPEC
    je .scrub_plain
    cmp eax, TLS_CT_HANDSHAKE
    je .hs
    cmp eax, TLS_CT_ALERT
    je .alert
    mov rax, AEGIS_ERR_PROTOCOL
    jmp .rx_fail
.app_data:
    mov rdi, [r12 + reenc_bridge.stage_ring]
    mov rdx, r14
    call aegis_ring_write
    jmp .scrub_plain
.hs:
    mov rdi, r12
    mov rdx, r14
    call _reenc_rx_handshake
    jmp .scrub_plain
.alert:
    cmp r14, 2
    jne .alert_bad
    cmp byte [rsi + 1], 0
    jne .alert_fatal
    ; close_notify: answer in kind on Session B and drain
    or qword [r12 + reenc_bridge.flags], REENC_FLAG_CLOSE_SEEN
    mov dword [r12 + reenc_bridge.state], REENC_STATE_DRAINING
    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, (2 * REENC_WORK_REGION)
    mov word [rdi], 0x0001          ; warning(1), close_notify(0)
    mov rsi, rdi
    mov rdi, r12
    mov edx, 2
    mov ecx, TLS_CT_ALERT
    mov r8d, REENC_SLOT_FLAG_NO_RESEAL
    call reenc_tx_seal_record
    jmp .scrub_plain
.alert_fatal:
    mov dword [r12 + reenc_bridge.state], REENC_STATE_ERROR
    mov rax, AEGIS_ERR_ALERT
    jmp .rx_fail
.alert_bad:
    mov rax, AEGIS_ERR_PROTOCOL
    jmp .rx_fail
.scrub_plain:
    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, (2 * REENC_WORK_REGION)
    mov rsi, r14
    call aegis_zeroize
    jmp .again

.pump_status:
    mov [rbp + 24], rdx
    jmp .finish
.rx_fail:
    mov [rbp + 24], rax
    jmp .finish

.finish:
    ; Hygiene: decrypted chunks and outbound frames never outlive the call
    mov rax, [rbp + 0]
    or rax, [rbp + 8]
    jz .no_scrub
    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, REENC_WORK_REGION
    mov esi, (2 * REENC_WORK_REGION)
    call aegis_zeroize
.no_scrub:
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_COALESCE_RECORDS
    jz .report
    mov rdi, r12
    call reenc_relay_flush_coalesced
.report:
    mov rax, [rbp + 24]
    test rax, rax
    jz .ok
    cmp rax, AEGIS_ERR_BACKPRESSURE
    jne .ret                        ; hard errors win over partial progress
    cmp qword [rbp + 0], 0
    je .ret
.ok:
    mov rax, [rbp + 0]
    jmp .ret
.closed:
    mov rax, AEGIS_ERR_CLOSED
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 32
