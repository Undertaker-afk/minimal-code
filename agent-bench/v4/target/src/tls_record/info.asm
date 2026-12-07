; ============================================================================
; tls_record/info.asm — Module Metadata, File Map & Parameter Helpers
; ============================================================================
; Module: tls_record (Worker w4)
; ISA:    x86-64 + SSE2 only (dual-ABI: Win64 & ELF64 via core/abi.inc)
;
; File Map:
;   - tls_record.inc      : Constants, RFC 8446 §5-§7.2 enums, struct layouts
;   - info.asm            : Component info, cipher/alert/content-type helpers
;   - record_wire.asm     : 5B header codec, length limits, aegis_ring streaming
;   - nonce_seq.asm       : RFC 8446 §5.3 BE64(seq)^IV nonce & seq guards
;   - inner_plaintext.asm : TLSInnerPlaintext builder & SSE2 backward pad scan
;   - epoch_rekey.asm     : Key install, KeyUpdate rotation, seal & open
;   - record_alert.asm    : Alert builder/parser, error mapping, CCS skip
;
; Public Symbol Summary:
;   info.asm:
;     - tls_record_component_info() -> aegis_component_info*
;     - tls_record_get_ctx_size() -> u64
;     - tls_record_cipher_is_valid(cipher_id) -> 1/0
;     - tls_record_cipher_key_len(cipher_id) -> bytes or err
;     - tls_record_cipher_iv_len(cipher_id) -> bytes or err
;     - tls_record_cipher_tag_len(cipher_id) -> bytes or err
;     - tls_record_ct_is_valid_wire(ct) -> 1/0
;     - tls_record_ct_is_valid_inner(ct) -> 1/0
;     - tls_record_ct_name(ct) -> cstr*
;     - tls_record_alert_name(desc) -> cstr*
;     - tls_record_set_pad_policy(ctx, policy, param) -> status
;   record_wire.asm:
;     - tls_record_hdr_parse(buf, len, hdr_out)
;     - tls_record_hdr_write(ct, ver, len, out5)
;     - tls_record_hdr_validate(hdr, is_encrypted, max_pt)
;     - tls_record_hdr_to_wire(hdr, out5)
;     - tls_record_acc_init(acc)
;     - tls_record_acc_reset(acc)
;     - tls_record_ring_peek_hdr(ring, hdr_out)
;     - tls_record_ring_pull_frame(acc, ring, out_buf, out_cap, hdr_out)
;     - tls_record_ring_push_frame(ring, ct, ver, payload, plen)
;     - tls_record_ring_has_complete_frame(ring)
;     - tls_record_wire_split_copy(src, len, chunk_sz, ring)
;   nonce_seq.asm:
;     - tls_nonce_build(iv12, seq, nonce12_out)
;     - tls_nonce_build_sse2(iv12, seq, nonce12_out)
;     - tls_seq_init(km, seq_start, seq_limit)
;     - tls_seq_get(km)
;     - tls_seq_remaining(km)
;     - tls_seq_check_available(km)
;     - tls_seq_advance(km)
;     - tls_seq_set_limit(km, limit)
;     - tls_seq_set_soft_limit(epoch_state, soft_limit)
;     - tls_seq_needs_rekey(epoch_state)
;     - tls_nonce_build_from_km(km, nonce12_out)
;   inner_plaintext.asm:
;     - tls_inner_calc_pad(content_len, policy, param, env_cbs, out_pad)
;     - tls_inner_build(content, clen, real_ct, pad_len, out, out_cap)
;     - tls_inner_build_policy(ctx, content, clen, real_ct, out, out_cap)
;     - tls_inner_parse(buf, len, out_clen, out_ct, out_pad)
;     - tls_inner_parse_scalar(buf, len, out_clen, out_ct, out_pad)
;     - tls_inner_validate_ct(real_ct, content_len)
;   epoch_rekey.asm:
;     - tls_record_ctx_init(ctx, aead_vtbl, hash_vtbl, env_cbs, flags)
;     - tls_record_ctx_reset(ctx)
;     - tls_record_ctx_destroy(ctx)
;     - tls_record_install_key(ctx, dir, cipher_id, epoch, key, iv)
;     - tls_record_set_traffic_secret(ctx, dir, cipher_id, epoch, secret32)
;     - tls_record_stage_key(ctx, dir, new_secret, cipher_id)
;     - tls_record_commit_key(ctx, dir)
;     - tls_record_rotate_key(ctx, dir, new_secret, cipher_id)
;     - tls_record_get_epoch(ctx, dir)
;     - tls_record_get_key_phase(ctx, dir)
;     - tls_record_get_seq(ctx, dir)
;     - tls_record_set_seq_limit(ctx, dir, limit)
;     - tls_record_seal(ctx, ct, pt, pt_len, out_buf, out_cap)
;     - tls_record_seal_padded(ctx, ct, pt, pt_len, pad_len, out_buf)
;     - tls_record_open(ctx, rec, rec_len, out_buf, out_cap, meta_out)
;     - tls_record_open_ring(ctx, ring, out_buf, out_cap, meta_out)
;     - tls_record_seal_ring(ctx, ct, pt, pt_len, ring)
;     - tls_record_build_key_update(req, out_buf, out_cap)
;     - tls_record_parse_key_update(buf, len, out_req)
;   record_alert.asm:
;     - tls_alert_build_payload(level, desc, out2)
;     - tls_alert_parse_payload(buf, len, out_level, out_desc)
;     - tls_alert_is_fatal(level, desc)
;     - tls_alert_for_error(err_code, out_level, out_desc)
;     - tls_alert_build_plaintext_record(level, desc, out_buf, out_cap)
;     - tls_alert_seal(ctx, level, desc, out_buf, out_cap)
;     - tls_alert_seal_for_error(ctx, err_code, out_buf, out_cap)
;     - tls_record_is_ccs(hdr, payload, plen)
;     - tls_record_skip_ccs_ring(ctx, ring)
;     - tls_record_last_alert(ctx, out_level, out_desc)
;     - tls_record_get_stats(ctx, stats_out)
;     - tls_record_reset_stats(ctx)
;
; Register & ABI Contract:
;   All exported symbols follow canonical SysV AMD64 argument passing:
;     Args 1..6 : rdi, rsi, rdx, rcx, r8, r9
;     Return    : rax (optional secondary value in rdx)
;     Preserved : rbx, rbp, r12, r13, r14, r15 (and xmm6..xmm15 on Win64)
;   All .asm files use `default rel` and `alignb` in `.bss`.
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "tls_record.inc"

section .rodata
_mod_name:      db "tls_record", 0
_mod_version:   db "0.4.0-tls13", 0

section .data
align 8
_tls_record_comp_info:
    dq 0                        ; name_ptr (populated lazily via RIP-rel)
    dq 0                        ; version_ptr (populated lazily via RIP-rel)
    dq 3800                     ; approximate LOC hint
    dq 0x00000001               ; flags: pure x86-64 + SSE2

section .rodata

; ContentType names
_ct_invalid:    db "invalid", 0
_ct_ccs:        db "change_cipher_spec", 0
_ct_alert:      db "alert", 0
_ct_handshake:  db "handshake", 0
_ct_appdata:    db "application_data", 0
_ct_unknown:    db "unknown", 0

; Alert description names
_al_close:      db "close_notify", 0
_al_unexp:      db "unexpected_message", 0
_al_badmac:     db "bad_record_mac", 0
_al_over:       db "record_overflow", 0
_al_hs_fail:    db "handshake_failure", 0
_al_ill_param:  db "illegal_parameter", 0
_al_decode:     db "decode_error", 0
_al_decrypt:    db "decrypt_error", 0
_al_proto_ver:  db "protocol_version", 0
_al_internal:   db "internal_error", 0
_al_user_canc:  db "user_canceled", 0
_al_no_app:     db "no_application_protocol", 0
_al_unknown:    db "unknown_alert", 0

section .text
global tls_record_component_info
global tls_record_get_ctx_size
global tls_record_cipher_is_valid
global tls_record_cipher_key_len
global tls_record_cipher_iv_len
global tls_record_cipher_tag_len
global tls_record_ct_is_valid_wire
global tls_record_ct_is_valid_inner
global tls_record_ct_name
global tls_record_alert_name
global tls_record_set_pad_policy

; ----------------------------------------------------------------------------
; tls_record_component_info() -> rax = aegis_component_info*
; Purpose  : Return static metadata descriptor for the tls_record module.
; Inputs   : none
; Return   : rax = pointer to static aegis_component_info
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_component_info:
    lea rax, [rel _tls_record_comp_info]
    cmp qword [rax + aegis_component_info.name_ptr], 0
    jne .ready
    push rcx
    lea rcx, [rel _mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _mod_version]
    mov [rax + aegis_component_info.version_ptr], rcx
    pop rcx
.ready:
    ret

; ----------------------------------------------------------------------------
; tls_record_get_ctx_size() -> rax = sizeof(tls_record_ctx)
; Purpose  : Return exact byte size of tls_record_ctx for callers/arenas.
; Inputs   : none
; Return   : rax = TLS_RECORD_CTX_SIZE (34208)
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_get_ctx_size:
    mov rax, TLS_RECORD_CTX_SIZE
    ret

; ----------------------------------------------------------------------------
; tls_record_cipher_is_valid(edi=cipher_id) -> rax = 1 if valid encrypted cipher, 0 else
; Purpose  : Check whether cipher_id is a supported TLS 1.3 AEAD cipher.
; Inputs   : edi = AEGIS_CIPHER_*
; Return   : rax = 1 (ChaCha20-Poly1305 or AES-128-GCM), 0 otherwise
; Clobbered: rcx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_cipher_is_valid:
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
; tls_record_cipher_key_len(edi=cipher_id) -> rax = key length in bytes or err
; Purpose  : Return symmetric key byte length for the given cipher ID.
; Inputs   : edi = AEGIS_CIPHER_*
; Return   : rax = 32 (ChaCha20), 16 (AES-128-GCM), 0 (NONE), or AEGIS_ERR_UNSUPPORTED
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_cipher_key_len:
    cmp edi, AEGIS_CIPHER_NONE
    je .none
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .chacha
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .aes128
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret
.none:
    xor eax, eax
    ret
.chacha:
    mov eax, 32
    ret
.aes128:
    mov eax, 16
    ret

; ----------------------------------------------------------------------------
; tls_record_cipher_iv_len(edi=cipher_id) -> rax = IV length in bytes or err
; Purpose  : Return static IV byte length for the given cipher ID.
; Inputs   : edi = AEGIS_CIPHER_*
; Return   : rax = 12 (encrypted ciphers), 0 (NONE), or AEGIS_ERR_UNSUPPORTED
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_cipher_iv_len:
    cmp edi, AEGIS_CIPHER_NONE
    je .none
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .iv12
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .iv12
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret
.none:
    xor eax, eax
    ret
.iv12:
    mov eax, TLS_REC_NONCE_LEN
    ret

; ----------------------------------------------------------------------------
; tls_record_cipher_tag_len(edi=cipher_id) -> rax = AEAD tag length or err
; Purpose  : Return AEAD authentication tag byte length for cipher ID.
; Inputs   : edi = AEGIS_CIPHER_*
; Return   : rax = 16 (encrypted ciphers), 0 (NONE), or AEGIS_ERR_UNSUPPORTED
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_cipher_tag_len:
    cmp edi, AEGIS_CIPHER_NONE
    je .none
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .tag16
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .tag16
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret
.none:
    xor eax, eax
    ret
.tag16:
    mov eax, TLS_REC_TAG_LEN
    ret

; ----------------------------------------------------------------------------
; tls_record_ct_is_valid_wire(edi=content_type) -> rax = 1 or 0
; Purpose  : Validate outer TLS wire record ContentType (20..23).
; Inputs   : edi = u8 content_type
; Return   : rax = 1 if in {20, 21, 22, 23}, else 0
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ct_is_valid_wire:
    xor eax, eax
    cmp edi, TLS_CT_CHANGE_CIPHER_SPEC
    jb .no
    cmp edi, TLS_CT_APPLICATION_DATA
    ja .no
    mov eax, 1
.no:
    ret

; ----------------------------------------------------------------------------
; tls_record_ct_is_valid_inner(edi=content_type) -> rax = 1 or 0
; Purpose  : Validate decrypted TLSInnerPlaintext ContentType (21..23).
;            RFC 8446 §5.4 forbids CCS (20) or Invalid (0) inside encrypted records.
; Inputs   : edi = u8 real_content_type
; Return   : rax = 1 if Alert(21), Handshake(22), or ApplicationData(23), else 0
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ct_is_valid_inner:
    xor eax, eax
    cmp edi, TLS_CT_ALERT
    jb .no
    cmp edi, TLS_CT_APPLICATION_DATA
    ja .no
    mov eax, 1
.no:
    ret

; ----------------------------------------------------------------------------
; tls_record_ct_name(edi=content_type) -> rax = cstr*
; Purpose  : Return human-readable ASCII name for TLS ContentType.
; Inputs   : edi = u8 content_type
; Return   : rax = null-terminated static string pointer
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ct_name:
    cmp edi, TLS_CT_INVALID
    je .inv
    cmp edi, TLS_CT_CHANGE_CIPHER_SPEC
    je .ccs
    cmp edi, TLS_CT_ALERT
    je .al
    cmp edi, TLS_CT_HANDSHAKE
    je .hs
    cmp edi, TLS_CT_APPLICATION_DATA
    je .app
    lea rax, [rel _ct_unknown]
    ret
.inv:
    lea rax, [rel _ct_invalid]
    ret
.ccs:
    lea rax, [rel _ct_ccs]
    ret
.al:
    lea rax, [rel _ct_alert]
    ret
.hs:
    lea rax, [rel _ct_handshake]
    ret
.app:
    lea rax, [rel _ct_appdata]
    ret

; ----------------------------------------------------------------------------
; tls_record_alert_name(edi=alert_desc) -> rax = cstr*
; Purpose  : Return human-readable ASCII name for TLS 1.3 alert description.
; Inputs   : edi = u8 alert description
; Return   : rax = null-terminated static string pointer
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_alert_name:
    cmp edi, TLS_ALERT_CLOSE_NOTIFY
    je .close
    cmp edi, TLS_ALERT_UNEXPECTED_MESSAGE
    je .unexp
    cmp edi, TLS_ALERT_BAD_RECORD_MAC
    je .badmac
    cmp edi, TLS_ALERT_RECORD_OVERFLOW
    je .over
    cmp edi, TLS_ALERT_HANDSHAKE_FAILURE
    je .hs_fail
    cmp edi, TLS_ALERT_ILLEGAL_PARAMETER
    je .ill
    cmp edi, TLS_ALERT_DECODE_ERROR
    je .decode
    cmp edi, TLS_ALERT_DECRYPT_ERROR
    je .decrypt
    cmp edi, TLS_ALERT_PROTOCOL_VERSION
    je .pver
    cmp edi, TLS_ALERT_INTERNAL_ERROR
    je .internal
    cmp edi, TLS_ALERT_USER_CANCELED
    je .userc
    cmp edi, TLS_ALERT_NO_APPLICATION_PROTOCOL
    je .noapp
    lea rax, [rel _al_unknown]
    ret
.close:
    lea rax, [rel _al_close]
    ret
.unexp:
    lea rax, [rel _al_unexp]
    ret
.badmac:
    lea rax, [rel _al_badmac]
    ret
.over:
    lea rax, [rel _al_over]
    ret
.hs_fail:
    lea rax, [rel _al_hs_fail]
    ret
.ill:
    lea rax, [rel _al_ill_param]
    ret
.decode:
    lea rax, [rel _al_decode]
    ret
.decrypt:
    lea rax, [rel _al_decrypt]
    ret
.pver:
    lea rax, [rel _al_proto_ver]
    ret
.internal:
    lea rax, [rel _al_internal]
    ret
.userc:
    lea rax, [rel _al_user_canc]
    ret
.noapp:
    lea rax, [rel _al_no_app]
    ret

; ----------------------------------------------------------------------------
; tls_record_set_pad_policy(rdi=ctx, esi=policy, edx=param) -> rax = status
; Purpose  : Configure TLSInnerPlaintext padding policy on a tls_record_ctx.
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_PAD_* (0=none, 1=fixed, 2=block_align, 3=jitter)
;            edx = policy parameter (pad_len, block_size, or max_jitter)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rax
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_set_pad_policy:
    test rdi, rdi
    jz .inval
    cmp esi, TLS_PAD_JITTER
    ja .inval
    cmp esi, TLS_PAD_FIXED
    je .check_fixed
    cmp esi, TLS_PAD_BLOCK_ALIGN
    je .check_block
    cmp esi, TLS_PAD_JITTER
    je .check_jitter
    ; TLS_PAD_NONE
    mov dword [rdi + tls_record_ctx.pad_policy], TLS_PAD_NONE
    mov dword [rdi + tls_record_ctx.pad_param], 0
    xor eax, eax
    ret
.check_fixed:
    cmp edx, TLS_REC_MAX_EXPANSION
    ja .inval
    jmp .store
.check_block:
    test edx, edx
    jz .inval
    cmp edx, TLS_REC_MAX_EXPANSION
    ja .inval
    jmp .store
.check_jitter:
    cmp edx, TLS_REC_MAX_EXPANSION
    ja .inval
.store:
    mov [rdi + tls_record_ctx.pad_policy], esi
    mov [rdi + tls_record_ctx.pad_param], edx
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
