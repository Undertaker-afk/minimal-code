; ============================================================================
; reencrypt/epoch_migrate.asm — Outbound TX Queue, Partial Drain & Epoch Migration
; ============================================================================
; Implements:
;   - reenc_tx_queue: descriptor ring of (plain slice, epoch, seq, state) paired
;     with the raw wire `aegis_ring` that holds sealed TLS 1.3 records
;   - Record sealing under the active Session B tx_key (TLSInnerPlaintext,
;     RFC 8446 section 5.3 nonce, AAD = record header) into the wire ring
;   - Partial socket drain with per-slot accounting (already-flushed bytes are
;     committed and never touched again)
;   - Atomic migration of unsent records on KeyUpdate / live cipher switch:
;     every slot that has not started draining is re-sealed under the new
;     epoch key in strict FIFO order and re-written in place in the wire ring
;   - Session A (rx) key advance when the peer sends KeyUpdate
;
; Slot lifecycle:
;     FREE -> SEALED -> (PARTIAL_DRAIN) -> COMMITTED -> FREE
;     SEALED slots that have not started draining may be re-sealed (RESEAL_PENDING
;     is transient inside migrate).  PARTIAL_DRAIN slots and slots flagged
;     REENC_SLOT_FLAG_NO_RESEAL (e.g. the KeyUpdate handshake record itself) are
;     "pinned": they, and everything queued before them, stay on the old epoch.
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern aegis_ring_peek
extern aegis_ring_write
extern aegis_ring_read
extern aegis_ring_consume
extern reenc_validate_bridge
extern reenc_build_tls_nonce
extern reenc_encode_tls_hdr
extern reenc_build_inner_pt
extern reenc_audit_retire_key
extern reenc_audit_release_key_ref
extern reenc_audit_check_auto_rekey
extern _reenc_audit_emit

section .rodata
_lbl_key:           db "key"
_lbl_iv:            db "iv"
_lbl_traffic_upd:   db "traffic upd"

section .text
global reenc_tx_queue_init
global reenc_tx_queue_reset
global reenc_tx_queue_avail_slots
global reenc_tx_queue_count
global reenc_tx_slot_at
global reenc_tx_pending_bytes
global reenc_tx_seal_record
global reenc_tx_seal_key_update
global reenc_tx_drain
global reenc_epoch_migrate
global reenc_migrate_epoch
global reenc_rewrite_ring_slot
global reenc_epoch_key_update
global reenc_epoch_cipher_switch
global reenc_epoch_next_secret
global reenc_epoch_rx_key_update
global reenc_seal_wire_record

; ----------------------------------------------------------------------------
; reenc_tx_queue_init(rdi=q*, rsi=slots*, rdx=cap_pow2, rcx=tx_ring*,
;                     r8=plain_ring*) -> status
; Purpose : Initialize the outbound descriptor queue over caller-owned storage.
; Inputs  : rdi = reenc_tx_queue*, rsi = reenc_tx_slot[cap], rdx = capacity
;           (power of two, 2..4096), rcx = aegis_ring* of wire bytes,
;           r8 = aegis_ring* of FIFO plaintext (NULL => slots keep external ptrs)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_tx_queue_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    cmp rdx, 2
    jb .inval
    cmp rdx, 4096
    ja .inval
    lea rax, [rdx - 1]
    test rax, rdx
    jnz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    mov rdi, r12
    xor esi, esi
    mov rdx, REENC_TX_QUEUE_SIZE
    call aegis_memset

    mov [r12 + reenc_tx_queue.slots], r13
    mov [r12 + reenc_tx_queue.cap], r14
    mov [r12 + reenc_tx_queue.tx_ring], r15
    mov [r12 + reenc_tx_queue.plain_ring], rbx

    mov rdi, r13
    xor esi, esi
    mov rax, r14
    shl rax, 6                      ; cap * REENC_TX_SLOT_SIZE
    mov rdx, rax
    call aegis_memset
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_tx_queue_reset(rdi=q*) -> void
; Purpose : Drop every descriptor and reset the paired rings to empty.
; Inputs  : rdi = reenc_tx_queue*
; Return  : none
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_tx_queue_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .done
    mov r12, rdi
    mov rdi, [r12 + reenc_tx_queue.slots]
    xor esi, esi
    mov rdx, [r12 + reenc_tx_queue.cap]
    shl rdx, 6
    call aegis_memset
    mov qword [r12 + reenc_tx_queue.head], 0
    mov qword [r12 + reenc_tx_queue.tail], 0
    mov qword [r12 + reenc_tx_queue.count], 0
    mov qword [r12 + reenc_tx_queue.total_committed], 0
    mov qword [r12 + reenc_tx_queue.total_resealed], 0
    mov qword [r12 + reenc_tx_queue.last_seq], 0
    mov rax, [r12 + reenc_tx_queue.tx_ring]
    test rax, rax
    jz .plain
    mov qword [rax + aegis_ring.head], 0
    mov qword [rax + aegis_ring.tail], 0
    mov qword [rax + aegis_ring.count], 0
.plain:
    mov rax, [r12 + reenc_tx_queue.plain_ring]
    test rax, rax
    jz .done
    mov qword [rax + aegis_ring.head], 0
    mov qword [rax + aegis_ring.tail], 0
    mov qword [rax + aegis_ring.count], 0
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_tx_queue_avail_slots(rdi=q*) -> rax = free descriptor slots
; Purpose : Report how many more records may be sealed before the queue is full.
; Inputs  : rdi = reenc_tx_queue*
; Return  : rax = cap - count
; Clobbers: rax
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_tx_queue_avail_slots:
    mov rax, [rdi + reenc_tx_queue.cap]
    sub rax, [rdi + reenc_tx_queue.count]
    ret

; ----------------------------------------------------------------------------
; reenc_tx_queue_count(rdi=q*) -> rax = active descriptor slots
; Inputs  : rdi = reenc_tx_queue*
; Return  : rax = number of un-committed slots
; Clobbers: rax
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_tx_queue_count:
    mov rax, [rdi + reenc_tx_queue.count]
    ret

; ----------------------------------------------------------------------------
; reenc_tx_slot_at(rdi=q*, rsi=i) -> rax = reenc_tx_slot* or NULL
; Purpose : Address the i-th live descriptor counted from the oldest (FIFO order).
; Inputs  : rdi = reenc_tx_queue*, rsi = index in [0, count)
; Return  : rax = slot pointer, NULL if i >= count
; Clobbers: rax, rcx
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_tx_slot_at:
    xor eax, eax
    cmp rsi, [rdi + reenc_tx_queue.count]
    jae .ret
    mov rax, [rdi + reenc_tx_queue.head]
    add rax, rsi
    mov rcx, [rdi + reenc_tx_queue.cap]
    dec rcx
    and rax, rcx
    shl rax, 6
    add rax, [rdi + reenc_tx_queue.slots]
.ret:
    ret

; ----------------------------------------------------------------------------
; reenc_tx_pending_bytes(rdi=bridge*) -> rax = unsent wire bytes
; Purpose : Bytes sealed into the wire ring that the socket has not yet drained.
; Inputs  : rdi = reenc_bridge*
; Return  : rax = ring count, or 0 when no queue is bound
; Clobbers: rax
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_tx_pending_bytes:
    xor eax, eax
    mov rcx, [rdi + reenc_bridge.tx_queue]
    test rcx, rcx
    jz .ret
    mov rcx, [rcx + reenc_tx_queue.tx_ring]
    test rcx, rcx
    jz .ret
    mov rax, [rcx + aegis_ring.count]
.ret:
    ret

; ----------------------------------------------------------------------------
; reenc_seal_wire_record(rdi=bridge*, rsi=key*, rdx=seq, rcx=pt, r8=pt_len,
;                        r9=real_ct | (pad_len << 8)) -> rax = wire_len / err
; Purpose : Build one complete TLS 1.3 application-protected record
;           [hdr5 | AEAD(inner plaintext) | tag16] into work region R1 using the
;           Session B vtable. Inner plaintext staging (R0) is zeroized.
; Inputs  : rdi = bridge*, rsi = aegis_key_material*, rdx = sequence number,
;           rcx = plaintext ptr (NULL iff pt_len == 0), r8 = plaintext length,
;           r9b = real content type, r9 >> 8 = padding byte count
; Return  : rax = 5 + pt_len + 1 + pad + 16, or negative error. Record is at
;           work_buf + REENC_WORK_REGION.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 64 ([0..16) nonce, [16] real_ct, [24] pad, [32] inner,
;                            [40] out_wire, [48] status)
; ----------------------------------------------------------------------------
reenc_seal_wire_record:
    FN_PROLOGUE 64
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8
    movzx eax, r9b
    mov [rbp + 16], rax
    shr r9, 8
    mov [rbp + 24], r9

    mov r8, [r12 + reenc_bridge.work_buf]
    test r8, r8
    jz .bad_state
    cmp qword [r12 + reenc_bridge.work_cap], REENC_TLS_MIN_WORK_CAP
    jb .bad_state
    mov rax, [r12 + reenc_bridge.aead_vt_b]
    test rax, rax
    jz .bad_state
    cmp qword [rax + aegis_aead_vtable.seal], 0
    je .bad_state

    mov rdi, r15
    mov rsi, rbx
    mov rdx, [rbp + 16]
    mov rcx, [rbp + 24]
    mov r9, REENC_WORK_REGION
    call reenc_build_inner_pt
    test rax, rax
    js .ret
    mov [rbp + 32], rax

    mov rdi, [r12 + reenc_bridge.work_buf]
    add rdi, REENC_WORK_REGION
    mov [rbp + 40], rdi
    mov esi, TLS_CT_APPLICATION_DATA
    mov rdx, [rbp + 32]
    add rdx, REENC_TLS_TAG_LEN
    call reenc_encode_tls_hdr
    test rax, rax
    jnz .scrub_err

    mov rdi, r13
    mov rsi, r14
    mov rdx, rbp
    call reenc_build_tls_nonce
    test rax, rax
    jnz .scrub_err

    mov rax, [r12 + reenc_bridge.aead_vt_b]
    mov rax, [rax + aegis_aead_vtable.seal]
    mov rdi, r13                    ; key material
    mov rsi, rbp                    ; nonce12
    mov rdx, [rbp + 40]             ; aad = record header
    mov ecx, REENC_TLS_HDR_LEN
    mov r8, [r12 + reenc_bridge.work_buf]
    mov r9, [rbp + 32]
    mov r10, [rbp + 40]
    lea r11, [r10 + REENC_TLS_HDR_LEN]
    add r10, REENC_TLS_HDR_LEN
    add r10, [rbp + 32]
    push r10                        ; arg8: tag16_out
    push r11                        ; arg7: ct_out
    call rax
    add rsp, 16
    mov [rbp + 48], rax

    ; Hygiene: scrub nonce and inner plaintext staging
    mov rdi, rbp
    mov esi, 16
    call aegis_zeroize
    mov rdi, [r12 + reenc_bridge.work_buf]
    mov rsi, [rbp + 32]
    call aegis_zeroize

    mov rax, [rbp + 48]
    test rax, rax
    js .ret
    mov rax, [rbp + 32]
    add rax, (REENC_TLS_HDR_LEN + REENC_TLS_TAG_LEN)
    jmp .ret
.scrub_err:
    mov [rbp + 48], rax
    mov rdi, rbp
    mov esi, 16
    call aegis_zeroize
    mov rdi, [r12 + reenc_bridge.work_buf]
    mov rsi, [rbp + 32]
    call aegis_zeroize
    mov rax, [rbp + 48]
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; reenc_tx_seal_record(rdi=bridge*, rsi=plain_ptr, rdx=plain_len, rcx=real_ct,
;                      r8=ws_flags) -> rax = wire_len / err
; Purpose : Seal one TLS record under the active tx_key into the wire ring and
;           append its descriptor to the queue. Fully atomic: on any error the
;           ring, queue and key sequence counter are untouched.
; Inputs  : rdi = bridge*, rsi = plaintext (WS frame bytes), rdx = length,
;           cl = real content type (23 data / 22 handshake / 21 alert),
;           r8 = REENC_SLOT_FLAG_* (CTRL_FRAME, NO_RESEAL, EXT_PLAIN)
; Return  : rax = wire bytes appended, AEGIS_ERR_AGAIN (queue full),
;           AEGIS_ERR_BACKPRESSURE (ring/plain_ring over high water),
;           AEGIS_ERR_SEQ_LIMIT, AEGIS_ERR_RECORD_OVERFLOW, other negative err
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 64 ([0] real_ct, [8] req flags, [16] pad, [24] wire_len,
;                            [32] slot flags, [40] ring_offset, [48] seq)
; ----------------------------------------------------------------------------
reenc_tx_seal_record:
    FN_PROLOGUE 64
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    movzx eax, cl
    mov [rbp + 0], rax
    mov [rbp + 8], r8

    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    mov r15, [r12 + reenc_bridge.tx_queue]
    test r15, r15
    jz .bad_state
    mov rax, [r15 + reenc_tx_queue.tx_ring]
    test rax, rax
    jz .bad_state
    cmp qword [rbp + 0], 0
    je .inval
    test r14, r14
    jz .len_ok
    test r13, r13
    jz .inval
.len_ok:
    cmp r14, REENC_TLS_MAX_PT
    ja .overflow
    mov eax, [r12 + reenc_bridge.tls_pad_len]
    mov [rbp + 16], rax
    lea rcx, [r14 + rax + 1]        ; inner plaintext length
    cmp rcx, REENC_TLS_MAX_PT
    ja .overflow
    add rcx, (REENC_TLS_HDR_LEN + REENC_TLS_TAG_LEN)
    mov [rbp + 24], rcx             ; wire_len

    lea rbx, [r12 + reenc_bridge.tx_key]
    mov rcx, [rbx + aegis_key_material.seq_limit]
    test rcx, rcx
    jz .seq_ok
    cmp [rbx + aegis_key_material.seq], rcx
    jae .seq_limit
.seq_ok:
    mov rax, [r15 + reenc_tx_queue.count]
    cmp rax, [r15 + reenc_tx_queue.cap]
    jae .again

    mov rdx, [r15 + reenc_tx_queue.tx_ring]
    mov rax, [rbp + 24]
    cmp rax, [rdx + aegis_ring.cap]
    ja .nomem
    add rax, [rdx + aegis_ring.count]
    cmp rax, [rdx + aegis_ring.high_water]
    ja .backpressure

    ; Decide where the plaintext lives for later re-sealing
    mov rax, [rbp + 8]
    and eax, (REENC_SLOT_FLAG_CTRL_FRAME | REENC_SLOT_FLAG_NO_RESEAL | REENC_SLOT_FLAG_EXT_PLAIN)
    test eax, REENC_SLOT_FLAG_NO_RESEAL
    jnz .flags_done
    test eax, REENC_SLOT_FLAG_EXT_PLAIN
    jnz .flags_done
    mov rdx, [r15 + reenc_tx_queue.plain_ring]
    test rdx, rdx
    jz .bad_state                   ; no FIFO plaintext and no stable external pointer
    mov rcx, [rdx + aegis_ring.cap]
    sub rcx, [rdx + aegis_ring.count]
    cmp r14, rcx
    ja .backpressure
    or eax, REENC_SLOT_FLAG_PLAIN_RING
    jmp .flags_done
.flags_done:
    mov [rbp + 32], rax

    ; Seal into work region R1
    mov rdi, r12
    mov rsi, rbx
    mov rdx, [rbx + aegis_key_material.seq]
    mov rcx, r13
    mov r8, r14
    mov r9, [rbp + 16]
    shl r9, 8
    or r9, [rbp + 0]
    call reenc_seal_wire_record
    test rax, rax
    js .ret
    cmp rax, [rbp + 24]
    jne .proto

    ; Commit: wire bytes
    mov rax, [r15 + reenc_tx_queue.tx_ring]
    mov rcx, [rax + aegis_ring.tail]
    mov [rbp + 40], rcx
    mov rdi, rax
    mov rsi, [r12 + reenc_bridge.work_buf]
    add rsi, REENC_WORK_REGION
    mov rdx, [rbp + 24]
    call aegis_ring_write
    cmp rax, [rbp + 24]
    jne .nomem

    ; Commit: FIFO plaintext copy
    test dword [rbp + 32], REENC_SLOT_FLAG_PLAIN_RING
    jz .fill_slot
    test r14, r14
    jz .fill_slot
    mov rdi, [r15 + reenc_tx_queue.plain_ring]
    mov rsi, r13
    mov rdx, r14
    call aegis_ring_write

.fill_slot:
    mov rax, [r15 + reenc_tx_queue.tail]
    mov rcx, rax
    shl rcx, 6
    add rcx, [r15 + reenc_tx_queue.slots]
    xor edx, edx
    test dword [rbp + 32], REENC_SLOT_FLAG_EXT_PLAIN
    jz .no_ext
    mov rdx, r13
.no_ext:
    mov [rcx + reenc_tx_slot.plain_ptr], rdx
    mov [rcx + reenc_tx_slot.plain_len], r14
    mov rdx, [rbp + 40]
    mov [rcx + reenc_tx_slot.ring_offset], rdx
    mov rdx, [rbp + 24]
    mov [rcx + reenc_tx_slot.wire_len], rdx
    mov qword [rcx + reenc_tx_slot.drained_bytes], 0
    mov rdx, [rbx + aegis_key_material.seq]
    mov [rcx + reenc_tx_slot.seq_assigned], rdx
    mov [r15 + reenc_tx_queue.last_seq], rdx
    mov edx, [rbx + aegis_key_material.epoch]
    mov [rcx + reenc_tx_slot.epoch_id], edx
    mov edx, [rbx + aegis_key_material.cipher_id]
    mov [rcx + reenc_tx_slot.cipher_id], edx
    mov dword [rcx + reenc_tx_slot.state], REENC_SLOT_SEALED
    mov rdx, [rbp + 0]
    shl rdx, 8
    or rdx, [rbp + 32]
    mov rsi, [rbp + 16]
    shl rsi, 16
    or rdx, rsi
    mov [rcx + reenc_tx_slot.ws_flags], edx

    inc rax
    mov rdx, [r15 + reenc_tx_queue.cap]
    dec rdx
    and rax, rdx
    mov [r15 + reenc_tx_queue.tail], rax
    inc qword [r15 + reenc_tx_queue.count]

    inc qword [rbx + aegis_key_material.seq]
    add [rbx + aegis_key_material.bytes_used], r14
    add [r12 + reenc_bridge.stats + reenc_stats.bytes_out_pt], r14
    inc qword [r12 + reenc_bridge.stats + reenc_stats.records_out]

    test qword [r12 + reenc_bridge.flags], REENC_FLAG_AUTO_REKEY
    jz .done
    mov rdi, r12
    call reenc_audit_check_auto_rekey
.done:
    mov rax, [rbp + 24]
    jmp .ret

.inval:
    mov rax, AEGIS_ERR_INVAL
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    jmp .ret
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    jmp .ret
.seq_limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    jmp .ret
.again:
    mov rax, AEGIS_ERR_AGAIN
    jmp .ret
.backpressure:
    mov rax, AEGIS_ERR_BACKPRESSURE
    jmp .ret
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    jmp .ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
.ret:
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; reenc_tx_seal_key_update(rdi=bridge*, rsi=request_update) -> rax = wire_len / err
; Purpose : Seal a TLS 1.3 KeyUpdate handshake message (RFC 8446 section 4.6.3)
;           under the *current* tx_key. The record is flagged NO_RESEAL so a
;           following reenc_epoch_migrate keeps it (and everything before it) on
;           the old epoch where the peer expects it.
; Inputs  : rdi = bridge*, esi = 1 for update_requested, 0 for update_not_requested
; Return  : rax = wire bytes appended or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 16 (5-byte handshake message at [rbp])
; ----------------------------------------------------------------------------
reenc_tx_seal_key_update:
    FN_PROLOGUE 16
    and esi, 1
    mov byte [rbp + 0], 24          ; HandshakeType key_update
    mov byte [rbp + 1], 0
    mov byte [rbp + 2], 0
    mov byte [rbp + 3], 1           ; length = 1
    mov [rbp + 4], sil
    mov rsi, rbp
    mov edx, 5
    mov ecx, TLS_CT_HANDSHAKE
    mov r8d, (REENC_SLOT_FLAG_NO_RESEAL | REENC_SLOT_FLAG_CTRL_FRAME)
    call reenc_tx_seal_record
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; _reenc_pop_head(rdi=bridge*, rsi=q*) -> void
; Purpose : Retire the oldest, fully drained slot: release its FIFO plaintext,
;           drop its reference on a superseded key, clear the descriptor.
; Inputs  : rdi = bridge*, rsi = queue
; Return  : none
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
_reenc_pop_head:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, [r13 + reenc_tx_queue.head]
    mov r15, r14
    shl r15, 6
    add r15, [r13 + reenc_tx_queue.slots]

    mov eax, [r15 + reenc_tx_slot.ws_flags]
    test eax, REENC_SLOT_FLAG_PLAIN_RING
    jz .no_plain
    mov rdi, [r13 + reenc_tx_queue.plain_ring]
    test rdi, rdi
    jz .no_plain
    mov rsi, [r15 + reenc_tx_slot.plain_len]
    call aegis_ring_consume
.no_plain:
    mov dword [r15 + reenc_tx_slot.state], REENC_SLOT_COMMITTED
    mov esi, [r15 + reenc_tx_slot.epoch_id]
    cmp esi, [r12 + reenc_bridge.tx_key + aegis_key_material.epoch]
    je .clear
    mov rdi, r12
    call reenc_audit_release_key_ref
.clear:
    mov rdi, r15
    xor esi, esi
    mov edx, REENC_TX_SLOT_SIZE
    call aegis_memset

    lea rax, [r14 + 1]
    mov rcx, [r13 + reenc_tx_queue.cap]
    dec rcx
    and rax, rcx
    mov [r13 + reenc_tx_queue.head], rax
    dec qword [r13 + reenc_tx_queue.count]
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_tx_drain(rdi=bridge*, rsi=dst, rdx=max_len) -> rax = bytes drained / err
; Purpose : Move up to max_len sealed wire bytes out of the ring (socket send
;           stand-in) and advance per-slot drain accounting. A slot whose last
;           byte leaves becomes COMMITTED and is popped; a slot split by max_len
;           is marked PARTIAL_DRAIN and is pinned to its epoch from then on.
; Inputs  : rdi = bridge*, rsi = destination buffer, rdx = capacity of dst
; Return  : rax = bytes copied (0 if nothing pending) or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_tx_drain:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    test r12, r12                   ; sealed bytes may be flushed in any live state
    jz .inval                       ; (including ERROR, so a final Close still leaves)
    cmp dword [r12 + reenc_bridge.magic], REENC_MAGIC
    jne .inval
    mov r15, [r12 + reenc_bridge.tx_queue]
    test r15, r15
    jz .bad_state
    mov rbx, [r15 + reenc_tx_queue.tx_ring]
    test rbx, rbx
    jz .bad_state

    mov rax, [rbx + aegis_ring.count]
    cmp r14, rax
    cmova r14, rax                  ; n = min(max_len, pending)
    test r14, r14
    jz .zero
    test r13, r13
    jz .inval

    mov rdi, rbx
    mov rsi, r13
    mov rdx, r14
    call aegis_ring_read
    mov r14, rax                    ; bytes actually read
    test r14, r14
    jle .zero

    ; Walk descriptors oldest -> newest distributing r14 bytes
    mov r13, r14
.walk:
    test r13, r13
    jz .account
    cmp qword [r15 + reenc_tx_queue.count], 0
    je .account
    mov rax, [r15 + reenc_tx_queue.head]
    shl rax, 6
    add rax, [r15 + reenc_tx_queue.slots]
    mov rcx, [rax + reenc_tx_slot.wire_len]
    mov rdx, [rax + reenc_tx_slot.drained_bytes]
    sub rcx, rdx                    ; unsent bytes of this slot
    cmp rcx, r13
    cmova rcx, r13
    add rdx, rcx
    mov [rax + reenc_tx_slot.drained_bytes], rdx
    sub r13, rcx
    cmp rdx, [rax + reenc_tx_slot.wire_len]
    jae .pop
    mov dword [rax + reenc_tx_slot.state], REENC_SLOT_PARTIAL_DRAIN
    jmp .account
.pop:
    mov rdi, r12
    mov rsi, r15
    call _reenc_pop_head
    jmp .walk

.account:
    add [r15 + reenc_tx_queue.total_committed], r14
    add [r12 + reenc_bridge.stats + reenc_stats.bytes_out_ct], r14
    mov rax, r14
    jmp .ret
.zero:
    xor eax, eax
    jmp .ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_rewrite_ring_slot(rdi=bridge*, rsi=slot*, rdx=wire, rcx=wire_len) -> status
; Purpose : Overwrite the sealed bytes of one still-unsent slot in the wire ring
;           with a freshly sealed record of identical length.
; Inputs  : rdi = bridge*, rsi = reenc_tx_slot*, rdx = new wire record,
;           rcx = wire_len (must equal slot->wire_len)
; Return  : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_rewrite_ring_slot:
    FN_PROLOGUE 0
    mov r12, [rdi + reenc_bridge.tx_queue]
    test r12, r12
    jz .bad_state
    mov r13, [r12 + reenc_tx_queue.tx_ring]
    test r13, r13
    jz .bad_state
    cmp rcx, [rsi + reenc_tx_slot.wire_len]
    jne .inval
    mov rax, [rsi + reenc_tx_slot.ring_offset]
    cmp rax, [r13 + aegis_ring.cap]
    jae .inval
    cmp rcx, [r13 + aegis_ring.count]
    ja .inval

    ; Unsent slots are laid out back to back from head; the slot's bytes start
    ; at ring_offset and run for wire_len.
    mov rdi, [r13 + aegis_ring.base]
    add rdi, rax
    mov rsi, rdx
    mov rdx, rcx
    call aegis_memcpy
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _reenc_reseal_slot(rdi=bridge*, rsi=slot*, rdx=plain_ring_off) -> status
; Purpose : Re-seal one queued slot under the (already installed) new tx_key at
;           the next sequence number and rewrite its bytes in the wire ring.
; Inputs  : rdi = bridge*, rsi = slot, rdx = offset of this slot's plaintext in
;           plain_ring (ignored for external plaintext)
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 16 ([0] plaintext source ptr, [8] scratch)
; ----------------------------------------------------------------------------
_reenc_reseal_slot:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, [r12 + reenc_bridge.tx_queue]
    lea rbx, [r12 + reenc_bridge.tx_key]

    mov qword [rbp + 0], 0
    mov eax, [r13 + reenc_tx_slot.ws_flags]
    test eax, REENC_SLOT_FLAG_PLAIN_RING
    jnz .from_ring
    test eax, REENC_SLOT_FLAG_EXT_PLAIN
    jz .bad_state
    mov rax, [r13 + reenc_tx_slot.plain_ptr]
    mov [rbp + 0], rax
    jmp .have_plain
.from_ring:
    mov rcx, [r13 + reenc_tx_slot.plain_len]
    mov rax, [r12 + reenc_bridge.work_buf]
    add rax, (2 * REENC_WORK_REGION)
    mov [rbp + 0], rax
    test rcx, rcx
    jz .have_plain
    mov rdi, [r15 + reenc_tx_queue.plain_ring]
    mov rsi, rax
    mov rdx, rcx
    mov rcx, r14
    call aegis_ring_peek
    cmp rax, [r13 + reenc_tx_slot.plain_len]
    jne .bad_state

.have_plain:
    mov rcx, [rbx + aegis_key_material.seq_limit]
    test rcx, rcx
    jz .seq_ok
    cmp [rbx + aegis_key_material.seq], rcx
    jae .seq_limit
.seq_ok:
    mov eax, [r13 + reenc_tx_slot.ws_flags]
    mov r9d, eax
    shr r9d, 8
    and r9d, 0xFF                   ; real content type
    shr eax, 16                     ; pad length
    shl rax, 8
    or r9, rax
    mov rdi, r12
    mov rsi, rbx
    mov rdx, [rbx + aegis_key_material.seq]
    mov rcx, [rbp + 0]
    mov r8, [r13 + reenc_tx_slot.plain_len]
    call reenc_seal_wire_record
    test rax, rax
    js .scrub

    mov rcx, rax
    mov rdi, r12
    mov rsi, r13
    mov rdx, [r12 + reenc_bridge.work_buf]
    add rdx, REENC_WORK_REGION
    call reenc_rewrite_ring_slot
    test rax, rax
    jnz .scrub

    mov rax, [rbx + aegis_key_material.seq]
    mov [r13 + reenc_tx_slot.seq_assigned], rax
    mov eax, [rbx + aegis_key_material.epoch]
    mov [r13 + reenc_tx_slot.epoch_id], eax
    mov eax, [rbx + aegis_key_material.cipher_id]
    mov [r13 + reenc_tx_slot.cipher_id], eax
    mov dword [r13 + reenc_tx_slot.state], REENC_SLOT_SEALED
    inc qword [rbx + aegis_key_material.seq]
    mov rax, [r13 + reenc_tx_slot.plain_len]
    add [rbx + aegis_key_material.bytes_used], rax
    xor eax, eax
.scrub:
    mov [rbp + 8], rax
    ; Scrub the plaintext copy held in R2 (ring-backed slots only)
    test dword [r13 + reenc_tx_slot.ws_flags], REENC_SLOT_FLAG_PLAIN_RING
    jz .out
    mov rdi, [rbp + 0]
    mov rsi, [r13 + reenc_tx_slot.plain_len]
    call aegis_zeroize
.out:
    mov rax, [rbp + 8]
    FN_EPILOGUE 16
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16
.seq_limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; reenc_migrate_epoch(rdi=bridge*, rsi=new_key*) -> rax = frames_resealed / err
; Purpose : Install a new Session B tx key (KeyUpdate epoch rotation and/or live
;           cipher switch) and re-encrypt every unsent queued record under it.
;           * bytes that already left the ring stay committed on the old epoch
;           * the pinned prefix (partially drained / NO_RESEAL slots and all
;             slots before them) stays on the old key, whose retired copy is
;             reference counted until that prefix drains
;           * all remaining slots are re-sealed oldest-first in the same ring
;             positions with consecutive sequence numbers of the new epoch
; Inputs  : rdi = bridge*, rsi = aegis_key_material* for the new epoch
;           (cipher_id 1 or 2, key, iv; seq/epoch are managed here)
; Return  : rax = number of frames re-sealed (>= 0) or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 48 ([0] pinned, [8] resealed, [16] plain off,
;                            [24] old seq, [32] old cipher, [40] old epoch)
; ----------------------------------------------------------------------------
reenc_migrate_epoch:
    FN_PROLOGUE 48
    mov r12, rdi
    mov r13, rsi
    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    test r13, r13
    jz .inval
    mov edi, [r13 + aegis_key_material.cipher_id]
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .cipher_ok
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    jne .unsupported
.cipher_ok:
    cmp dword [r12 + reenc_bridge.state], REENC_STATE_READY
    jne .bad_state
    mov r14, [r12 + reenc_bridge.tx_queue]
    test r14, r14
    jz .bad_state
    mov rax, [r12 + reenc_bridge.aead_vt_b]
    test rax, rax
    jz .bad_state
    lea rbx, [r12 + reenc_bridge.tx_key]

    ; ---- 1. pinned prefix: last slot that is draining or flagged NO_RESEAL
    mov qword [rbp + 0], 0
    mov qword [rbp + 16], 0
    xor r15d, r15d                  ; i
.scan:
    cmp r15, [r14 + reenc_tx_queue.count]
    jae .scan_done
    mov rax, [r14 + reenc_tx_queue.head]
    add rax, r15
    mov rcx, [r14 + reenc_tx_queue.cap]
    dec rcx
    and rax, rcx
    shl rax, 6
    add rax, [r14 + reenc_tx_queue.slots]
    cmp qword [rax + reenc_tx_slot.drained_bytes], 0
    jne .pin
    cmp dword [rax + reenc_tx_slot.state], REENC_SLOT_PARTIAL_DRAIN
    je .pin
    test dword [rax + reenc_tx_slot.ws_flags], REENC_SLOT_FLAG_NO_RESEAL
    jz .scan_next
.pin:
    lea rcx, [r15 + 1]
    mov [rbp + 0], rcx
.scan_next:
    inc r15
    jmp .scan
.scan_done:

    ; plaintext offset of the first resealable slot = bytes of pinned ring-backed slots
    xor r15d, r15d
.off_loop:
    cmp r15, [rbp + 0]
    jae .off_done
    mov rsi, r15
    mov rdi, r14
    call reenc_tx_slot_at
    test dword [rax + reenc_tx_slot.ws_flags], REENC_SLOT_FLAG_PLAIN_RING
    jz .off_next
    mov rcx, [rax + reenc_tx_slot.plain_len]
    add [rbp + 16], rcx
.off_next:
    inc r15
    jmp .off_loop
.off_done:

    ; ---- 2. retire the superseded key (refcnt = pinned slots still on it)
    mov rdi, r12
    mov rsi, rbx
    mov rdx, [rbp + 0]
    call reenc_audit_retire_key
    test rax, rax
    js .ret                         ; nothing has been modified yet

    mov dword [r12 + reenc_bridge.state], REENC_STATE_REKEYING

    ; ---- 3. install the new epoch key
    mov rax, [rbx + aegis_key_material.seq]
    mov [rbp + 24], rax
    mov eax, [rbx + aegis_key_material.cipher_id]
    mov [rbp + 32], rax
    mov eax, [rbx + aegis_key_material.epoch]
    mov [rbp + 40], rax

    mov rdi, rbx
    mov rsi, r13
    mov edx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy
    mov rax, [rbp + 40]
    inc eax
    mov [rbx + aegis_key_material.epoch], eax
    ; keep the running record counter so the peer sees monotonic sequence numbers
    mov rax, [rbp + 24]
    mov [rbx + aegis_key_material.seq], rax
    mov qword [rbx + aegis_key_material.bytes_used], 0
    cmp qword [rbx + aegis_key_material.seq_limit], 0
    jne .limit_ok
    mov eax, REENC_DEFAULT_SEQ_LIMIT
    mov [rbx + aegis_key_material.seq_limit], rax
.limit_ok:

    ; ---- 4. FIFO re-seal of every resealable slot
    mov qword [rbp + 8], 0
    mov r15, [rbp + 0]              ; i = pinned
.reseal_loop:
    cmp r15, [r14 + reenc_tx_queue.count]
    jae .reseal_done
    mov rdi, r14
    mov rsi, r15
    call reenc_tx_slot_at
    mov r13, rax
    mov dword [r13 + reenc_tx_slot.state], REENC_SLOT_RESEAL_PENDING
    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp + 16]
    call _reenc_reseal_slot
    test rax, rax
    jnz .fail
    test dword [r13 + reenc_tx_slot.ws_flags], REENC_SLOT_FLAG_PLAIN_RING
    jz .rs_next
    mov rcx, [r13 + reenc_tx_slot.plain_len]
    add [rbp + 16], rcx
.rs_next:
    inc qword [rbp + 8]
    mov rcx, [r13 + reenc_tx_slot.plain_len]
    add [r12 + reenc_bridge.stats + reenc_stats.bytes_resealed], rcx
    inc r15
    jmp .reseal_loop
.reseal_done:

    ; ---- 5. accounting
    mov rcx, [rbp + 8]
    add [r14 + reenc_tx_queue.total_resealed], rcx
    add [r12 + reenc_bridge.stats + reenc_stats.frames_resealed], rcx
    test rcx, rcx
    jz .stats
    mov rax, [rbx + aegis_key_material.seq]
    dec rax
    mov [r14 + reenc_tx_queue.last_seq], rax
.stats:
    inc qword [r12 + reenc_bridge.stats + reenc_stats.epoch_transitions]
    mov eax, [rbx + aegis_key_material.cipher_id]
    cmp rax, [rbp + 32]
    je .no_switch
    inc qword [r12 + reenc_bridge.stats + reenc_stats.cipher_switches]
    mov rdi, r12
    mov esi, REENC_AUDIT_EVT_CIPHER_SWITCH
    mov rdx, [rbp + 32]
    mov ecx, [rbx + aegis_key_material.cipher_id]
    call _reenc_audit_emit
.no_switch:
    mov rdi, r12
    mov esi, REENC_AUDIT_EVT_EPOCH_MIGRATE
    mov edx, [rbx + aegis_key_material.epoch]
    mov rcx, [rbp + 8]
    call _reenc_audit_emit
    mov dword [r12 + reenc_bridge.state], REENC_STATE_READY
    mov qword [r12 + reenc_bridge.audit + reenc_audit_cfg.pending_rekey_flags], 0
    mov rax, [rbp + 8]
    jmp .ret

.fail:
    mov [r12 + reenc_bridge.last_err], rax
    mov qword [r12 + reenc_bridge.last_err_locus], 0x4D49          ; 'MI'
    mov dword [r12 + reenc_bridge.state], REENC_STATE_ERROR
    jmp .ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    jmp .ret
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    jmp .ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.ret:
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; reenc_epoch_migrate(rdi=bridge*, rsi=new_key*) -> rax = frames_resealed / err
; Purpose : Public entry point for epoch / cipher migration (see
;           reenc_migrate_epoch for the full contract).
; Inputs  : rdi = bridge*, rsi = aegis_key_material* (new epoch)
; Return  : rax = frames re-sealed or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : tail call
; ----------------------------------------------------------------------------
reenc_epoch_migrate:
    jmp reenc_migrate_epoch

; ----------------------------------------------------------------------------
; _reenc_derive_km(rdi=bridge*, rsi=secret32, rdx=cipher_id, rcx=out_km*) -> status
; Purpose : Derive key and IV for a traffic secret via hash_vt HKDF-Expand-Label
;           (labels "key" and "iv", same scheme as tls_record) into a fresh
;           aegis_key_material with seq = 0 and the default sequence limit.
; Inputs  : rdi = bridge*, rsi = 32-byte traffic secret, edx = cipher id (1/2),
;           rcx = aegis_key_material* out
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 16
; ----------------------------------------------------------------------------
_reenc_derive_km:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14d, edx
    mov r15, rcx
    test r13, r13
    jz .inval
    mov ebx, 32
    cmp r14d, AEGIS_CIPHER_CHACHA20_POLY1305
    je .have_len
    mov ebx, 16
    cmp r14d, AEGIS_CIPHER_AES_128_GCM
    jne .unsupported
.have_len:
    mov rax, [r12 + reenc_bridge.hash_vt]
    test rax, rax
    jz .unsupported
    mov rax, [rax + aegis_hash_vtable.hkdf_expand_label]
    test rax, rax
    jz .unsupported
    mov [rbp + 0], rax

    mov rdi, r15
    xor esi, esi
    mov edx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memset

    mov rdi, r13
    lea rsi, [rel _lbl_key]
    mov edx, 3
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [r15 + aegis_key_material.key]
    sub rsp, 8
    push rbx                        ; arg7: key length
    mov rax, [rbp + 0]
    call rax
    add rsp, 16
    test rax, rax
    js .ret

    mov rdi, r13
    lea rsi, [rel _lbl_iv]
    mov edx, 2
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [r15 + aegis_key_material.iv]
    sub rsp, 8
    push qword TLS_IV_LEN           ; arg7: iv length
    mov rax, [rbp + 0]
    call rax
    add rsp, 16
    test rax, rax
    js .ret

    mov [r15 + aegis_key_material.cipher_id], r14d
    mov qword [r15 + aegis_key_material.seq], 0
    mov eax, REENC_DEFAULT_SEQ_LIMIT
    mov [r15 + aegis_key_material.seq_limit], rax
    xor eax, eax
    jmp .ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    jmp .ret
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
.ret:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; reenc_epoch_next_secret(rdi=bridge*, rsi=old_secret32, rdx=out_secret32) -> status
; Purpose : application_traffic_secret_N+1 = HKDF-Expand-Label(secret_N,
;           "traffic upd", "", 32) (RFC 8446 section 7.2).
; Inputs  : rdi = bridge*, rsi = current secret, rdx = output (32 bytes; may alias rsi)
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 48 (derived secret staged at [rbp], 32 bytes)
; ----------------------------------------------------------------------------
reenc_epoch_next_secret:
    FN_PROLOGUE 48
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    test r13, r13
    jz .inval
    test r14, r14
    jz .inval
    mov rax, [r12 + reenc_bridge.hash_vt]
    test rax, rax
    jz .unsupported
    mov rax, [rax + aegis_hash_vtable.hkdf_expand_label]
    test rax, rax
    jz .unsupported
    mov rdi, r13
    lea rsi, [rel _lbl_traffic_upd]
    mov edx, 11
    xor ecx, ecx
    xor r8d, r8d
    mov r9, rbp
    sub rsp, 8
    push qword 32
    call rax
    add rsp, 16
    test rax, rax
    js .scrub
    mov rdi, r14
    mov rsi, rbp
    mov edx, 32
    call aegis_memcpy
    xor eax, eax
.scrub:
    mov r15, rax
    mov rdi, rbp
    mov esi, 32
    call aegis_zeroize
    mov rax, r15
    FN_EPILOGUE 48
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 48
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; reenc_epoch_key_update(rdi=bridge*, rsi=traffic_secret32, rdx=new_cipher_id)
;                        -> rax = frames_resealed / err
; Purpose : KeyUpdate epoch rotation of Session B: derive key/IV from the *new*
;           application traffic secret and migrate unsent records onto it.
; Inputs  : rdi = bridge*, rsi = next traffic secret (see reenc_epoch_next_secret),
;           edx = new cipher id (0 keeps the current cipher)
; Return  : rax = frames re-sealed or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 128 (aegis_key_material staging)
; ----------------------------------------------------------------------------
reenc_epoch_key_update:
    FN_PROLOGUE 128
    mov r12, rdi
    test edx, edx
    jnz .have_cipher
    mov edx, [r12 + reenc_bridge.tx_key + aegis_key_material.cipher_id]
.have_cipher:
    mov rcx, rbp
    call _reenc_derive_km
    test rax, rax
    jnz .scrub
    mov rdi, r12
    mov rsi, rbp
    call reenc_migrate_epoch
.scrub:
    mov r13, rax
    mov rdi, rbp
    mov esi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov rax, r13
    FN_EPILOGUE 128

; ----------------------------------------------------------------------------
; reenc_epoch_cipher_switch(rdi=bridge*, rsi=new_cipher_id, rdx=new_key32,
;                           rcx=new_iv12) -> rax = frames_resealed / err
; Purpose : Live cipher-suite switch (ChaCha20-Poly1305 <-> AES-128-GCM) with
;           caller-supplied key and IV; unsent records are re-sealed under it.
; Inputs  : rdi = bridge*, esi = new cipher id, rdx = key bytes (32 for ChaCha20,
;           first 16 for AES-128-GCM), rcx = 12-byte IV
; Return  : rax = frames re-sealed or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 128
; ----------------------------------------------------------------------------
reenc_epoch_cipher_switch:
    FN_PROLOGUE 128
    mov r12, rdi
    mov r13d, esi
    mov r14, rdx
    mov r15, rcx
    test r14, r14
    jz .inval
    test r15, r15
    jz .inval
    mov ebx, 32
    cmp r13d, AEGIS_CIPHER_CHACHA20_POLY1305
    je .have_len
    mov ebx, 16
    cmp r13d, AEGIS_CIPHER_AES_128_GCM
    jne .unsupported
.have_len:
    mov rdi, rbp
    xor esi, esi
    mov edx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memset
    mov [rbp + aegis_key_material.cipher_id], r13d
    lea rdi, [rbp + aegis_key_material.key]
    mov rsi, r14
    mov rdx, rbx
    call aegis_memcpy
    lea rdi, [rbp + aegis_key_material.iv]
    mov rsi, r15
    mov edx, TLS_IV_LEN
    call aegis_memcpy
    mov eax, REENC_DEFAULT_SEQ_LIMIT
    mov [rbp + aegis_key_material.seq_limit], rax
    mov rdi, r12
    mov rsi, rbp
    call reenc_migrate_epoch
    mov r13, rax
    mov rdi, rbp
    mov esi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov rax, r13
    FN_EPILOGUE 128
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 128
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 128

; ----------------------------------------------------------------------------
; reenc_epoch_rx_key_update(rdi=bridge*, rsi=traffic_secret32, rdx=new_cipher_id)
;                           -> status
; Purpose : Advance the Session A (inbound) key after the peer's KeyUpdate: derive
;           key/IV from the new secret, retire the old rx key (no queued slot
;           depends on it) and restart the receive sequence at 0.
; Inputs  : rdi = bridge*, rsi = next inbound traffic secret, edx = cipher id
;           (0 keeps the current rx cipher)
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11
; Stack   : FN_PROLOGUE 128
; ----------------------------------------------------------------------------
reenc_epoch_rx_key_update:
    FN_PROLOGUE 128
    mov r12, rdi
    call reenc_validate_bridge
    test rax, rax
    jnz .ret
    test edx, edx
    jnz .have_cipher
    mov edx, [r12 + reenc_bridge.rx_key + aegis_key_material.cipher_id]
.have_cipher:
    mov rdi, r12
    mov rcx, rbp
    call _reenc_derive_km
    test rax, rax
    jnz .scrub

    mov rdi, r12
    lea rsi, [r12 + reenc_bridge.rx_key]
    xor edx, edx
    call reenc_audit_retire_key
    test rax, rax
    js .scrub

    mov eax, [r12 + reenc_bridge.rx_key + aegis_key_material.epoch]
    inc eax
    mov [rbp + aegis_key_material.epoch], eax
    lea rdi, [r12 + reenc_bridge.rx_key]
    mov rsi, rbp
    mov edx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy
    and qword [r12 + reenc_bridge.flags], ~REENC_FLAG_RX_REKEY_PENDING
    inc qword [r12 + reenc_bridge.stats + reenc_stats.epoch_transitions]
    xor eax, eax
.scrub:
    mov r13, rax
    mov rdi, rbp
    mov esi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov rax, r13
.ret:
    FN_EPILOGUE 128
