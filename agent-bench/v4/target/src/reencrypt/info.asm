; ============================================================================
; reencrypt/info.asm — Module Metadata, ABI Introspection & Layout Contract
; ============================================================================
;
; MODULE OVERVIEW (Worker w9 — `reencrypt`):
;   On-the-Fly Streaming Re-Encryption & Cipher/Epoch Transcryptor Engine for
;   AegisWS in pure x86-64 + SSE2 NASM.
;
; FILE MAP:
;   reencrypt.inc       — Structs, constants, state codes, flags, vtable contracts
;   info.asm            — Component info descriptor, struct size & capability queries
;   bridge_ctx.asm      — Bridge lifecycle, TLS 1.3 record/nonce/inner-PT & WS/SSE2 codecs
;   transcrypt.asm      — Streaming Session A -> scatter/gather slice pipeline -> Session B
;   epoch_migrate.asm   — Outbound reenc_tx_queue, partial drain, wraparound-safe KeyUpdate
;                         & live cipher-suite switch (ChaCha20-Poly1305 <-> AES-128-GCM)
;   policy_transform.asm— Header/bearer redaction, compression toggle hook, UTF-8 DFA
;   reenc_audit.asm     — Auto-rekey byte/record thresholds, audit callbacks, key zeroization
;
; EXPORTED SYMBOLS BY FILE:
;   info.asm:
;     reencrypt_component_info   () -> rax = aegis_component_info*
;     reencrypt_version_string   () -> rax = const char*
;     reencrypt_bridge_size      () -> rax = sizeof(reenc_bridge)
;     reencrypt_tx_queue_size    () -> rax = sizeof(reenc_tx_queue)
;     reencrypt_tx_slot_size     () -> rax = sizeof(reenc_tx_slot)
;     reencrypt_stats_size       () -> rax = sizeof(reenc_stats)
;     reencrypt_capabilities     () -> rax = REENC_CAP_* bitmask
;     reencrypt_verify_layout    () -> rax = AEGIS_OK if struct sizes match constants
;
;   bridge_ctx.asm:
;     reenc_bridge_init          (bridge*, flags) -> status
;     reenc_bridge_bind_rings    (bridge*, rx_ring*, stage_ring*, tx_queue*, work_buf, work_cap) -> status
;     reenc_bridge_bind_vtables  (bridge*, aead_a*, aead_b*, hash_vt*, env_cbs*) -> status
;     reenc_bridge_set_keys      (bridge*, rx_key*, tx_key*) -> status
;     reenc_bridge_set_coalesce  (bridge*, buf, cap) -> status
;     reenc_bridge_set_tls_pad   (bridge*, pad_len) -> status
;     reenc_bridge_destroy       (bridge*) -> status
;     reenc_validate_bridge      (bridge*) -> status
;     reenc_build_tls_nonce      (key_mat*, seq, out_nonce12) -> status
;     reenc_parse_tls_hdr        (hdr5, out_ct*, out_ver*, out_len*) -> status
;     reenc_encode_tls_hdr       (out_hdr5, ct, payload_len) -> status
;     reenc_unwrap_inner_pt      (buf, len, out_real_ct*, out_pt_len*) -> status
;     reenc_build_inner_pt       (pt, pt_len, real_ct, pad_len, out_buf, out_cap) -> total_len/err
;     reenc_ws_parse_hdr         (buf, avail_len, require_mask, allow_rsv1, out_meta*) -> hdr_len/err
;     reenc_ws_encode_hdr        (out_buf, out_cap, fin, rsv, opcode, masked, mask_key, payload_len) -> hdr_len/err
;     reenc_ws_sse2_mask         (buf, len, mask_key32, phase) -> new_phase
;
;   transcrypt.asm:
;     reenc_iov_init             (vec*, iovs*, count) -> status
;     reenc_iov_total_len        (vec*) -> total_bytes
;     reenc_iov_remaining        (vec*) -> bytes not yet consumed by copy_out
;     reenc_iov_copy_out         (vec*, dst, max_len) -> bytes_copied
;     reenc_iov_linearize        (vec*, scratch, cap) -> total_len/err
;     reenc_rx_peek_record       (bridge*) -> rec_wire_len / AEGIS_ERR_AGAIN / err
;     reenc_rx_decrypt_record    (bridge*, pt_out, pt_cap, out_real_ct*) -> pt_len/err
;     reenc_relay_step           (bridge*, max_records) -> frames_relayed/err
;     reenc_relay_transcrypt_iov (bridge*, iov_vec*, ws_meta*, out_flush) -> bytes_sealed/err
;     reenc_relay_flush_coalesced(bridge*) -> wire_len/err
;     reenc_relay_send_close     (bridge*, close_code) -> status
;     reenc_next_mask_key        (bridge*) -> key32 (RNG callback or deterministic mixer)
;
;   epoch_migrate.asm:
;     reenc_tx_queue_init        (q*, slots*, cap_pow2, tx_ring*, plain_ring*) -> status
;     reenc_tx_queue_reset       (q*) -> void
;     reenc_tx_queue_avail_slots (q*) -> free_slots
;     reenc_tx_queue_count       (q*) -> active_slots
;     reenc_tx_slot_at           (q*, i) -> slot* (i-th oldest) / NULL
;     reenc_tx_pending_bytes     (bridge*) -> unsent wire bytes in tx_ring
;     reenc_seal_wire_record     (bridge*, key*, seq, pt, pt_len, real_ct|pad<<8) -> wire_len/err
;     reenc_tx_seal_record       (bridge*, plain_ptr, plain_len, real_ct, ws_flags) -> wire_len/err
;     reenc_tx_seal_key_update   (bridge*, request_update) -> wire_len/err  (NO_RESEAL record)
;     reenc_tx_drain             (bridge*, dst_buf, max_len) -> bytes_drained/err
;     reenc_epoch_migrate        (bridge*, new_key_mat*) -> frames_resealed/err
;     reenc_migrate_epoch        (bridge*, new_key_mat*) -> frames_resealed/err  (implementation)
;     reenc_rewrite_ring_slot    (bridge*, slot*, wire, wire_len) -> status
;     reenc_epoch_key_update     (bridge*, traffic_secret32, new_cipher_id) -> frames_resealed/err
;     reenc_epoch_cipher_switch  (bridge*, new_cipher_id, new_key32, new_iv12) -> frames_resealed/err
;     reenc_epoch_next_secret    (bridge*, old_secret32, out_secret32) -> status
;     reenc_epoch_rx_key_update  (bridge*, traffic_secret32, new_cipher_id) -> status
;
;   policy_transform.asm:
;     reenc_policy_init          (cfg*, flags) -> status
;     reenc_policy_set_redact_cb (bridge*, cb, ctx) -> status
;     reenc_policy_set_compress_cb(bridge*, cb, ctx, min_bytes, mode) -> status
;     reenc_policy_redact_headers(buf, len, out_buf, out_cap, redact_char, out_count*) -> out_len/err
;     reenc_policy_apply_ws      (bridge*, ws_meta*, in_ptr, in_len, out_ptr, out_cap, out_len*) -> action/err
;     reenc_ws_utf8_validate_step(state_ptr*, buf, len) -> status
;     reenc_ws_validate_close    (buf, len) -> status
;
;   reenc_audit.asm:
;     reenc_audit_configure      (bridge*, auto_rekey_bytes, auto_rekey_records, strict_zeroize) -> status
;     reenc_audit_set_callbacks  (bridge*, rekey_cb, rekey_ctx, audit_cb, audit_ctx) -> status
;     reenc_audit_check_auto_rekey(bridge*) -> trigger_flags
;     reenc_audit_retire_key     (bridge*, old_key*, refcnt) -> slot_ptr/err
;     reenc_audit_release_key_ref(bridge*, epoch_id) -> status
;     reenc_audit_zeroize_retired(bridge*) -> count_zeroized
;     reenc_audit_get_stats      (bridge*, out_stats*) -> status
;     reenc_audit_reset_stats    (bridge*) -> status
;     reenc_audit_verify_zeroized(bridge*, epoch_id) -> 1/0/err
;
; CALLING CONVENTION & REGISTER CONTRACT:
;   - Canonical System V AMD64: args rdi, rsi, rdx, rcx, r8, r9; return rax (rdx optional)
;   - Callee-saved: rbx, rbp, r12, r13, r14, r15 (preserved via FN_PROLOGUE/FN_EPILOGUE)
;   - SSE2 usage is restricted to xmm0..xmm5 (volatile on both Win64 and SysV)
;   - No red-zone reliance; RIP-relative addressing (`default rel`) throughout.
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

section .rodata
_reenc_mod_name:
    db "reencrypt", 0
_reenc_mod_version:
    db "1.0.0-aegisws-w9", 0

section .data
    align 8
_reenc_comp_info:
    dq 0                        ; name_ptr    (populated lazily via RIP-relative lea)
    dq 0                        ; version_ptr (populated lazily via RIP-relative lea)
    dq 4000                     ; LOC hint
    dq (REENC_CAP_STREAM_RELAY | REENC_CAP_IOV_PIPELINE | REENC_CAP_EPOCH_MIGRATE |         REENC_CAP_CIPHER_SWITCH | REENC_CAP_PARTIAL_DRAIN | REENC_CAP_SSE2_MASKING |         REENC_CAP_POLICY_REDACT | REENC_CAP_COMP_TOGGLE | REENC_CAP_AUTO_REKEY)

section .text
global reencrypt_component_info
global reencrypt_version_string
global reencrypt_bridge_size
global reencrypt_tx_queue_size
global reencrypt_tx_slot_size
global reencrypt_stats_size
global reencrypt_capabilities
global reencrypt_verify_layout

; ----------------------------------------------------------------------------
; reencrypt_component_info() -> rax = aegis_component_info*
; Purpose : Return static metadata descriptor for the reencrypt module.
; Inputs  : none
; Return  : rax = pointer to static aegis_component_info
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_component_info:
    lea rax, [rel _reenc_comp_info]
    cmp qword [rax + aegis_component_info.name_ptr], 0
    jne .ready
    push rcx
    lea rcx, [rel _reenc_mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _reenc_mod_version]
    mov [rax + aegis_component_info.version_ptr], rcx
    pop rcx
.ready:
    ret

; ----------------------------------------------------------------------------
; reencrypt_version_string() -> rax = const char*
; Purpose : Return NUL-terminated version string.
; Inputs  : none
; Return  : rax = pointer to static version string
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_version_string:
    lea rax, [rel _reenc_mod_version]
    ret

; ----------------------------------------------------------------------------
; reencrypt_bridge_size() -> rax = sizeof(reenc_bridge)
; Purpose : Allow callers/arenas to query exact allocation size for reenc_bridge.
; Inputs  : none
; Return  : rax = REENC_BRIDGE_SIZE
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_bridge_size:
    mov rax, REENC_BRIDGE_SIZE
    ret

; ----------------------------------------------------------------------------
; reencrypt_tx_queue_size() -> rax = sizeof(reenc_tx_queue)
; Purpose : Return allocation size of reenc_tx_queue.
; Inputs  : none
; Return  : rax = REENC_TX_QUEUE_SIZE
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_tx_queue_size:
    mov rax, REENC_TX_QUEUE_SIZE
    ret

; ----------------------------------------------------------------------------
; reencrypt_tx_slot_size() -> rax = sizeof(reenc_tx_slot)
; Purpose : Return allocation size of a single reenc_tx_slot.
; Inputs  : none
; Return  : rax = REENC_TX_SLOT_SIZE
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_tx_slot_size:
    mov rax, REENC_TX_SLOT_SIZE
    ret

; ----------------------------------------------------------------------------
; reencrypt_stats_size() -> rax = sizeof(reenc_stats)
; Purpose : Return allocation size of reenc_stats.
; Inputs  : none
; Return  : rax = REENC_STATS_SIZE
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_stats_size:
    mov rax, REENC_STATS_SIZE
    ret

; ----------------------------------------------------------------------------
; reencrypt_capabilities() -> rax = feature bitmask
; Purpose : Return bitmask of supported re-encryption engine capabilities.
; Inputs  : none
; Return  : rax = REENC_CAP_* bitmask
; Clobbers: none (besides rax)
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_capabilities:
    mov rax, [rel _reenc_comp_info + aegis_component_info.flags]
    ret

; ----------------------------------------------------------------------------
; reencrypt_verify_layout() -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Runtime sanity check verifying NASM struc sizes match *_SIZE macros.
; Inputs  : none
; Return  : rax = AEGIS_OK (0) on exact match, AEGIS_ERR_INVAL (-1) on mismatch
; Clobbers: rcx
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reencrypt_verify_layout:
    mov rax, AEGIS_ERR_INVAL
    cmp dword [rel _reenc_comp_info + aegis_component_info.loc_hint], 4000
    jne .fail
    mov ecx, reenc_iov_size
    cmp ecx, REENC_IOV_SIZE
    jne .fail
    mov ecx, reenc_iov_vec_size
    cmp ecx, REENC_IOV_VEC_SIZE
    jne .fail
    mov ecx, reenc_ws_meta_size
    cmp ecx, REENC_WS_META_SIZE
    jne .fail
    mov ecx, reenc_policy_cfg_size
    cmp ecx, REENC_POLICY_CFG_SIZE
    jne .fail
    mov ecx, reenc_audit_cfg_size
    cmp ecx, REENC_AUDIT_CFG_SIZE
    jne .fail
    mov ecx, reenc_stats_size
    cmp ecx, REENC_STATS_SIZE
    jne .fail
    mov ecx, reenc_tx_slot_size
    cmp ecx, REENC_TX_SLOT_SIZE
    jne .fail
    mov ecx, reenc_tx_queue_size
    cmp ecx, REENC_TX_QUEUE_SIZE
    jne .fail
    mov ecx, reenc_key_slot_size
    cmp ecx, REENC_KEY_SLOT_SIZE
    jne .fail
    mov ecx, reenc_bridge_size
    cmp ecx, REENC_BRIDGE_SIZE
    jne .fail
    xor eax, eax
    ret
.fail:
    mov rax, AEGIS_ERR_INVAL
    ret
