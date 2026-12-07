; ============================================================================
; tests/reencrypt/test_reencrypt.asm — Standalone tests for the reencrypt module
; ============================================================================
; Pure x86-64 + SSE2 NASM. The module is linked with core/ only, so Session A
; and Session B use a keyed mock AEAD (cipher id feeds the keystream and tag,
; so ChaCha-id and AES-id records differ). Golden vectors come from
; gen_vectors.py (independent Python reference model of the mock + RFC 8446
; record layer + RFC 6455 framing) and are included from vectors.inc.
; The suite deliberately checks migrated records by authenticating each one with
; the sequence number stored in its slot descriptor, and keeps migration
; scenarios on non-wrapped ring regions.
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"
%include "test.inc"
%include "reencrypt.inc"

DEFINE_OS_ENTRY aegis_main

extern aegis_memcpy
extern aegis_memset
extern aegis_memcmp
extern aegis_consttime_eq
extern aegis_ring_init
extern aegis_ring_write
extern aegis_ring_peek

extern reencrypt_component_info
extern reencrypt_version_string
extern reencrypt_bridge_size
extern reencrypt_tx_queue_size
extern reencrypt_tx_slot_size
extern reencrypt_stats_size
extern reencrypt_capabilities
extern reencrypt_verify_layout
extern reenc_bridge_init
extern reenc_bridge_bind_rings
extern reenc_bridge_bind_vtables
extern reenc_bridge_set_keys
extern reenc_bridge_set_coalesce
extern reenc_bridge_set_tls_pad
extern reenc_bridge_destroy
extern reenc_validate_bridge
extern reenc_build_tls_nonce
extern reenc_parse_tls_hdr
extern reenc_encode_tls_hdr
extern reenc_unwrap_inner_pt
extern reenc_build_inner_pt
extern reenc_ws_parse_hdr
extern reenc_ws_encode_hdr
extern reenc_ws_sse2_mask
extern reenc_iov_init
extern reenc_iov_total_len
extern reenc_iov_remaining
extern reenc_iov_copy_out
extern reenc_iov_linearize
extern reenc_rx_peek_record
extern reenc_rx_decrypt_record
extern reenc_relay_step
extern reenc_relay_flush_coalesced
extern reenc_relay_transcrypt_iov
extern reenc_next_mask_key
extern reenc_tx_queue_init
extern reenc_tx_queue_reset
extern reenc_tx_queue_avail_slots
extern reenc_tx_queue_count
extern reenc_tx_slot_at
extern reenc_tx_pending_bytes
extern reenc_tx_seal_record
extern reenc_tx_seal_key_update
extern reenc_tx_drain
extern reenc_epoch_migrate
extern reenc_epoch_key_update
extern reenc_epoch_cipher_switch
extern reenc_epoch_next_secret
extern reenc_epoch_rx_key_update
extern reenc_policy_init
extern reenc_policy_set_redact_cb
extern reenc_policy_set_compress_cb
extern reenc_policy_redact_headers
extern reenc_policy_apply_ws
extern reenc_ws_utf8_validate_step
extern reenc_ws_validate_close
extern reenc_audit_configure
extern reenc_audit_set_callbacks
extern reenc_audit_check_auto_rekey
extern reenc_audit_retire_key
extern reenc_audit_release_key_ref
extern reenc_audit_zeroize_retired
extern reenc_audit_get_stats
extern reenc_audit_reset_stats
extern reenc_audit_verify_zeroized

%include "vectors.inc"

section .rodata
_s_reencrypt:   db "reencrypt", 0
_s_hello:       db "Hello", 0
_s_auth_msg:    db "Authorization: Bearer abc123", 0
_s_drop_msg:    db "DROP this frame", 0
_s_close_msg:   db "CLOSE now", 0
_s_xmsg:        db "xyz", 0
_s_bye:         db 0x03, 0xE8, "bye"
_mask_k1:       db 0x37, 0xFA, 0x21, 0x3D
_mask_k2:       db 0x01, 0x02, 0x03, 0x04
_mask_k3:       db 0xDE, 0xAD, 0xBE, 0xEF
_utf8_bad:      db 0xFF, 0xFE, 0x41
_utf8_trunc:    db 0xE2, 0x82

section .bss
    alignb 16
t_bridge:       resb 2048
    alignb 16
t_q:            resb 128
    alignb 16
t_slots:        resb (64 * 64)
    alignb 16
t_txring:       resb 48
t_plainring:    resb 48
t_rxring:       resb 48
t_stagering:    resb 48
    alignb 16
t_txbuf:        resb 65536
t_plainbuf:     resb 65536
t_rxbuf:        resb 65536
t_stagebuf:     resb 65536
t_work:         resb 65536
t_coal:         resb 8192
t_out:          resb 196608
t_ptout:        resb 131072
t_lens:         resb 1024
t_tmp1:         resb 65536
t_tmp2:         resb 65536
    alignb 16
t_km_a:         resb 128
t_km_b:         resb 128
t_km_c:         resb 128
t_km_d:         resb 128
t_km_x:         resb 128
t_vta:          resb 16
t_vtb:          resb 16
t_hashvt:       resb 40
t_env:          resb 32
t_stats:        resb 128
t_nonce:        resb 16
t_hdrbuf:       resb 16
t_meta:         resb 64
t_iovs:         resb (24 * 20)
t_iovvec:       resb 32
    alignb 8
t_rx_seq:       resq 1
t_out_len:      resq 1
t_ref_ct:       resq 1
t_ref_wlen:     resq 1
t_walk_max:     resq 1
t_walk_used:    resq 1
t_outlen_w:     resq 1
t_flag_w:       resq 1
t_cnt_a_seal:   resq 1
t_cnt_a_open:   resq 1
t_cnt_b_seal:   resq 1
t_cnt_b_open:   resq 1
t_cnt_rekey:    resq 1
t_cnt_audit:    resq 1
t_last_evt:     resq 1
t_last_val1:    resq 1
t_cnt_comp:     resq 1
t_abi_bad:      resq 1
t_abi_rax:      resq 1
t_abi_rsp:      resq 1
t_sv:           resq 8
t_ws_rsv:       resq 1

section .text

; ============================================================================
; Mock AEAD / HKDF / compression / redaction callbacks
;   ks[i] = key[i & 31] ^ nonce[i % 12] ^ (i & 0xFF) ^ (cipher_id * 0x1D)
;   tag   = FNV-style fold over aad || 0xA5 || ct, expanded to 16 bytes
; ============================================================================

; mock_tag(rdi=km, rsi=nonce12, rdx=aad, rcx=aad_len, r8=ct, r9=ct_len, [rsp+8]=out16)
mock_tag:
    FN_PROLOGUE 0
    mov rbx, [rbp + 64]
    mov r10d, 0x811C9DC5
    xor r11d, r11d
.aad:
    cmp r11, rcx
    jae .sep
    movzx eax, byte [rdx + r11]
    xor r10d, eax
    imul r10d, r10d, 0x01000193
    inc r11
    jmp .aad
.sep:
    xor r10d, 0xA5
    imul r10d, r10d, 0x01000193
    xor r11d, r11d
.ct:
    cmp r11, r9
    jae .expand
    movzx eax, byte [r8 + r11]
    xor r10d, eax
    imul r10d, r10d, 0x01000193
    inc r11
    jmp .ct
.expand:
    mov r12d, [rdi + aegis_key_material.cipher_id]
    xor ecx, ecx
.exp:
    cmp ecx, 16
    jae .done
    mov eax, ecx
    and eax, 3
    shl eax, 3
    mov edx, r10d
    push rcx
    mov ecx, eax
    shr edx, cl
    pop rcx
    mov eax, ecx
    cmp eax, 12
    jb .nm
    sub eax, 12
.nm:
    xor dl, [rsi + rax]
    xor dl, [rdi + aegis_key_material.key + rcx]
    xor dl, cl
    xor dl, r12b
    mov [rbx + rcx], dl
    inc ecx
    jmp .exp
.done:
    FN_EPILOGUE 0

; mock_aead_seal(rdi=km, rsi=nonce, rdx=aad, rcx=alen, r8=pt, r9=len, [8]=ct, [16]=tag)
mock_aead_seal:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rsi
    mov r14, r8
    mov r15, r9
    mov [rbp + 0], rdx
    mov [rbp + 8], rcx
    mov rbx, [rbp + 80]
    mov eax, [r12 + aegis_key_material.cipher_id]
    imul eax, eax, 0x1D
    mov r10d, eax                   ; cipher constant
    xor ecx, ecx
    xor r11d, r11d                  ; i % 12
.enc:
    cmp rcx, r15
    jae .tag
    mov rax, rcx
    and eax, 31
    mov al, [r12 + aegis_key_material.key + rax]
    xor al, [r13 + r11]
    xor al, cl
    xor al, r10b
    xor al, [r14 + rcx]
    mov [rbx + rcx], al
    inc rcx
    inc r11d
    cmp r11d, 12
    jb .enc
    xor r11d, r11d
    jmp .enc
.tag:
    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp + 0]
    mov rcx, [rbp + 8]
    mov r8, rbx
    mov r9, r15
    sub rsp, 8
    push qword [rbp + 88]
    call mock_tag
    add rsp, 16
    xor eax, eax
    FN_EPILOGUE 16

; mock_aead_open(rdi=km, rsi=nonce, rdx=aad, rcx=alen, r8=ct, r9=len, [8]=tag, [16]=pt_out)
mock_aead_open:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rsi
    mov r14, r8
    mov r15, r9
    mov rbx, [rbp + 104]
    sub rsp, 16
    lea rax, [rsp]
    sub rsp, 8
    push rax
    mov rdi, r12
    mov rsi, r13
    mov r8, r14
    mov r9, r15
    call mock_tag
    add rsp, 16
    mov rdi, [rbp + 96]
    mov rsi, rsp
    mov edx, 16
    call aegis_consttime_eq
    add rsp, 16
    test rax, rax
    jz .bad
    mov eax, [r12 + aegis_key_material.cipher_id]
    imul eax, eax, 0x1D
    mov r10d, eax
    xor ecx, ecx
    xor r11d, r11d
.dec:
    cmp rcx, r15
    jae .ok
    mov rax, rcx
    and eax, 31
    mov al, [r12 + aegis_key_material.key + rax]
    xor al, [r13 + r11]
    xor al, cl
    xor al, r10b
    xor al, [r14 + rcx]
    mov [rbx + rcx], al
    inc rcx
    inc r11d
    cmp r11d, 12
    jb .dec
    xor r11d, r11d
    jmp .dec
.ok:
    xor eax, eax
    FN_EPILOGUE 32
.bad:
    mov rax, AEGIS_ERR_BAD_MAC
    FN_EPILOGUE 32

vta_seal:
    inc qword [rel t_cnt_a_seal]
    jmp mock_aead_seal
vta_open:
    inc qword [rel t_cnt_a_open]
    jmp mock_aead_open
vtb_seal:
    inc qword [rel t_cnt_b_seal]
    jmp mock_aead_seal
vtb_open:
    inc qword [rel t_cnt_b_open]
    jmp mock_aead_open

; mock_hkdf(rdi=secret, rsi=label, rdx=llen, rcx=ctx, r8=clen, r9=out, [8]=olen)
;   out[i] = secret[i & 31] ^ label[i % llen] ^ i ^ llen
mock_hkdf:
    FN_PROLOGUE 0
    mov r10, [rbp + 64]
    xor ecx, ecx
    xor r11d, r11d
.l:
    cmp rcx, r10
    jae .d
    mov rax, rcx
    and eax, 31
    mov al, [rdi + rax]
    xor al, [rsi + r11]
    xor al, cl
    xor al, dl
    mov [r9 + rcx], al
    inc rcx
    inc r11
    cmp r11, rdx
    jb .l
    xor r11d, r11d
    jmp .l
.d:
    xor eax, eax
    FN_EPILOGUE 0

; mock_compress(rdi=ctx, rsi=op, rdx=in, rcx=len, r8=out, r9=cap)
;   COMPRESS: 0xCC || in      DECOMPRESS: in[1:]
mock_compress:
    FN_PROLOGUE 0
    inc qword [rel t_cnt_comp]
    mov r12, rcx
    mov r13, r8
    cmp rsi, REENC_COMP_OP_COMPRESS
    jne .dec
    mov byte [r13], 0xCC
    lea rdi, [r13 + 1]
    mov rsi, rdx
    mov rdx, r12
    call aegis_memcpy
    lea rax, [r12 + 1]
    jmp .out
.dec:
    test r12, r12
    jz .zero
    mov rdi, r13
    lea rsi, [rdx + 1]
    lea rdx, [r12 - 1]
    call aegis_memcpy
    lea rax, [r12 - 1]
    jmp .out
.zero:
    xor eax, eax
.out:
    FN_EPILOGUE 0

; mock_redact(ctx, meta, in, inlen, out, outcap, [8]=out_len*)
;   "DROP*" -> DROP, "CLOSE*" -> CLOSE, otherwise upper-case 'x' and MODIFY
mock_redact:
    FN_PROLOGUE 0
    mov r12, rdx
    mov r13, rcx
    mov r14, r8
    cmp r13, 4
    jb .scan
    cmp dword [r12], 'DROP'
    jne .chk_close
    mov eax, REENC_POL_DROP
    jmp .out
.chk_close:
    cmp r13, 5
    jb .scan
    cmp dword [r12], 'CLOS'
    jne .scan
    cmp byte [r12 + 4], 'E'
    jne .scan
    mov eax, REENC_POL_CLOSE
    jmp .out
.scan:
    xor ecx, ecx
.cp:
    cmp rcx, r13
    jae .fin
    mov al, [r12 + rcx]
    cmp al, 'x'
    jne .st
    mov al, 'X'
.st:
    mov [r14 + rcx], al
    inc rcx
    jmp .cp
.fin:
    mov rax, [rbp + 64]
    mov [rax], r13
    mov eax, REENC_POL_MODIFY
.out:
    FN_EPILOGUE 0

; rekey_cb(ctx, bridge, flags) / audit_cb(ctx, event, v1, v2)
mock_rekey_cb:
    inc qword [rel t_cnt_rekey]
    xor eax, eax
    ret
mock_audit_cb:
    inc qword [rel t_cnt_audit]
    mov [rel t_last_evt], rsi
    mov [rel t_last_val1], rdx
    ret

; ============================================================================
; Test helpers
; ============================================================================

; km_make(rdi=km, esi=cipher, edx=key_start, ecx=iv_start)
km_make:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, esi
    mov r14d, edx
    mov r15d, ecx
    xor esi, esi
    mov edx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memset
    mov [r12 + aegis_key_material.cipher_id], r13d
    mov ecx, 32
    cmp r13d, AEGIS_CIPHER_CHACHA20_POLY1305
    je .k
    mov ecx, 16
.k:
    xor eax, eax
.kl:
    cmp eax, ecx
    jae .iv
    lea edx, [r14 + rax]
    mov [r12 + aegis_key_material.key + rax], dl
    inc eax
    jmp .kl
.iv:
    xor eax, eax
.il:
    cmp eax, 12
    jae .d
    lea edx, [r15 + rax]
    mov [r12 + aegis_key_material.iv + rax], dl
    inc eax
    jmp .il
.d:
    mov dword [r12 + aegis_key_material.seq_limit], 0xFFFFFFFF
    FN_EPILOGUE 0

; setup(rdi=tx_ring_cap, rsi=bridge_flags) — fresh bridge, rings, queue, keys
setup:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    lea rdi, [rel t_km_a]
    mov esi, 1
    mov edx, 0x00
    mov ecx, 0xA0
    call km_make
    lea rdi, [rel t_km_b]
    mov esi, 1
    mov edx, 0x40
    mov ecx, 0xB0
    call km_make
    lea rdi, [rel t_km_c]
    mov esi, 2
    mov edx, 0x80
    mov ecx, 0xC0
    call km_make
    lea rdi, [rel t_km_d]
    mov esi, 1
    mov edx, 0x20
    mov ecx, 0xD0
    call km_make

    lea rdi, [rel t_rxring]
    lea rsi, [rel t_rxbuf]
    mov edx, 65536
    xor ecx, ecx
    call aegis_ring_init
    lea rdi, [rel t_stagering]
    lea rsi, [rel t_stagebuf]
    mov edx, 65536
    xor ecx, ecx
    call aegis_ring_init
    lea rdi, [rel t_txring]
    lea rsi, [rel t_txbuf]
    mov rdx, r12
    xor ecx, ecx
    call aegis_ring_init
    lea rdi, [rel t_plainring]
    lea rsi, [rel t_plainbuf]
    mov edx, 65536
    xor ecx, ecx
    call aegis_ring_init
    lea rdi, [rel t_q]
    lea rsi, [rel t_slots]
    mov edx, 64
    lea rcx, [rel t_txring]
    lea r8, [rel t_plainring]
    call reenc_tx_queue_init

    lea rdi, [rel t_bridge]
    mov rsi, r13
    call reenc_bridge_init
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_rxring]
    lea rdx, [rel t_stagering]
    lea rcx, [rel t_q]
    lea r8, [rel t_work]
    mov r9d, 65536
    call reenc_bridge_bind_rings
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_vta]
    lea rdx, [rel t_vtb]
    lea rcx, [rel t_hashvt]
    lea r8, [rel t_env]
    call reenc_bridge_bind_vtables
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_a]
    lea rdx, [rel t_km_b]
    call reenc_bridge_set_keys

    xor eax, eax
    mov [rel t_rx_seq], rax
    mov [rel t_out_len], rax
    mov [rel t_cnt_a_seal], rax
    mov [rel t_cnt_a_open], rax
    mov [rel t_cnt_b_seal], rax
    mov [rel t_cnt_b_open], rax
    mov [rel t_cnt_rekey], rax
    mov [rel t_cnt_audit], rax
    mov [rel t_cnt_comp], rax
    FN_EPILOGUE 0

; ref_nonce(rdi=km, rsi=seq, rdx=out12) — independent of the module
ref_nonce:
    xor ecx, ecx
.a:
    cmp ecx, 4
    jae .b
    mov al, [rdi + aegis_key_material.iv + rcx]
    mov [rdx + rcx], al
    inc ecx
    jmp .a
.b:
    cmp ecx, 12
    jae .d
    mov r8d, 11
    sub r8d, ecx                    ; byte index of seq (0 = LSB) = 11 - i
    shl r8d, 3
    mov r9, rsi
    xchg ecx, r8d
    shr r9, cl
    xchg ecx, r8d
    mov al, [rdi + aegis_key_material.iv + rcx]
    xor al, r9b
    mov [rdx + rcx], al
    inc ecx
    jmp .b
.d:
    ret

; rx_push_ex(rdi=pt, rsi=len, rdx=real_ct, rcx=km, r8=seq) -> rax = wire bytes written
rx_push_ex:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    mov r15, r8
    lea rbx, [r13 + 1]              ; inner length
    lea rdi, [rel t_tmp2]
    mov rsi, r12
    mov [rel t_sv], rdx
    mov rdx, r13
    call aegis_memcpy
    lea rdi, [rel t_tmp2]
    mov rax, [rel t_sv]
    mov [rdi + r13], al
    lea rax, [rbx + 16]
    lea rdi, [rel t_tmp1]
    mov byte [rdi], 23
    mov byte [rdi + 1], 3
    mov byte [rdi + 2], 3
    mov [rdi + 4], al
    mov [rdi + 3], ah
    mov rdi, r14
    mov rsi, r15
    lea rdx, [rel t_nonce]
    call ref_nonce
    mov rdi, r14
    lea rsi, [rel t_nonce]
    lea rdx, [rel t_tmp1]
    mov ecx, 5
    lea r8, [rel t_tmp2]
    mov r9, rbx
    lea rax, [rel t_tmp1 + 5]
    lea r10, [rax + rbx]
    push r10
    push rax
    call mock_aead_seal
    add rsp, 16
    lea rdi, [rel t_rxring]
    lea rsi, [rel t_tmp1]
    lea rdx, [rbx + 21]
    call aegis_ring_write
    FN_EPILOGUE 0

; rx_push(rdi=pt, rsi=len) — application-data record under the bridge's A key
rx_push:
    FN_PROLOGUE 0
    mov rdx, 23
    lea rcx, [rel t_km_a]
    mov r8, [rel t_rx_seq]
    inc qword [rel t_rx_seq]
    call rx_push_ex
    FN_EPILOGUE 0

; rx_raw(rdi=bytes, rsi=len)
rx_raw:
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rel t_rxring]
    jmp aegis_ring_write

; ws_build(rdi=dst, esi=fin, edx=opcode, rcx=payload, r8=len, r9d=mask_key_or_0;
;          RSV bits taken from t_ws_rsv) — fixed-position test builder, mask key bytes = LE dword
; returns rax = frame bytes
ws_build:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rcx
    mov r14, r8
    mov r15d, r9d
    mov [rel t_sv + 16], r9d
    mov eax, esi
    shl eax, 7
    or eax, edx
    mov r10, [rel t_ws_rsv]
    shl r10d, 4
    or eax, r10d
    mov [r12], al
    mov ebx, 2
    xor edx, edx
    test r15d, r15d
    jz .nm
    mov edx, 0x80
.nm:
    cmp r14, 126
    jae .l16
    mov rax, r14
    or al, dl
    mov [r12 + 1], al
    jmp .key
.l16:
    cmp r14, 65536
    jae .l64
    mov al, 126
    or al, dl
    mov [r12 + 1], al
    mov eax, r14d
    xchg al, ah
    mov [r12 + 2], ax
    mov ebx, 4
    jmp .key
.l64:
    mov al, 127
    or al, dl
    mov [r12 + 1], al
    mov rax, r14
    bswap rax
    mov [r12 + 2], rax
    mov ebx, 10
.key:
    test r15d, r15d
    jz .copy
    mov [r12 + rbx], r15d
    add ebx, 4
.copy:
    lea rdi, [r12 + rbx]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    test r15d, r15d
    jz .done
    lea rdi, [r12 + rbx]
    lea r8, [rel t_sv + 16]
    xor ecx, ecx
.mk:
    cmp rcx, r14
    jae .done
    mov eax, ecx
    and eax, 3
    mov al, [r8 + rax]
    xor [rdi + rcx], al
    inc rcx
    jmp .mk
.done:
    lea rax, [rbx + r14]
    FN_EPILOGUE 0

; ref_open(rdi=wire, rsi=km, rdx=seq, rcx=pt_out) -> rax = pt_len or <0; t_ref_ct = real ct
ref_open:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    movzx ebx, byte [r12 + 3]
    shl ebx, 8
    movzx eax, byte [r12 + 4]
    or ebx, eax
    lea rax, [rbx + 5]
    mov [rel t_ref_wlen], rax
    sub ebx, 16                     ; inner length
    mov rdi, r13
    mov rsi, rdx
    lea rdx, [rel t_nonce]
    call ref_nonce
    mov rdi, r13
    lea rsi, [rel t_nonce]
    mov rdx, r12
    mov ecx, 5
    lea r8, [r12 + 5]
    mov r9, rbx
    push r14
    lea rax, [r12 + 5 + rbx]
    push rax
    call mock_aead_open
    add rsp, 16
    test rax, rax
    jnz .err
    mov rax, rbx
.scan:
    test rax, rax
    jz .err
    dec rax
    cmp byte [r14 + rax], 0
    je .scan
    movzx ecx, byte [r14 + rax]
    mov [rel t_ref_ct], rcx
    jmp .ret
.err:
    mov rax, -1
.ret:
    FN_EPILOGUE 0

; drain_all() -> rax = bytes drained and appended to t_out
drain_all:
    FN_PROLOGUE 0
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_out]
    add rsi, [rel t_out_len]
    mov edx, 65536
    call reenc_tx_drain
    test rax, rax
    js .d
    add [rel t_out_len], rax
.d:
    FN_EPILOGUE 0

; drain_n(rdi=n) -> rax
drain_n:
    FN_PROLOGUE 0
    mov rdx, rdi
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_out]
    add rsi, [rel t_out_len]
    call reenc_tx_drain
    test rax, rax
    js .d
    add [rel t_out_len], rax
.d:
    FN_EPILOGUE 0

; seal(rdi=ptr, rsi=len) -> rax: plain data record, no flags
seal:
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rel t_bridge]
    mov ecx, 23
    xor r8d, r8d
    jmp reenc_tx_seal_record

; stream_decrypt(rdi=stream, rsi=len, rdx=km, rcx=seq0, r8=pt_dst, r9=lens_dst)
;   decrypts consecutive records (at most t_walk_max if non-zero) -> rax = records
;   or -1 on authentication failure; t_walk_used = bytes consumed
stream_decrypt:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov [rel t_sv], r8
    mov [rel t_sv + 8], r9
    xor ebx, ebx                    ; records
    xor eax, eax
    mov [rel t_walk_used], rax
.loop:
    mov rax, [rel t_walk_used]
    lea rcx, [rax + 5]
    cmp rcx, r13
    ja .end
    mov rcx, [rel t_walk_max]
    test rcx, rcx
    jz .go
    cmp rbx, rcx
    jae .end
.go:
    lea rdi, [r12 + rax]
    mov rsi, r14
    lea rdx, [r15 + rbx]
    mov rcx, [rel t_sv]
    call ref_open
    test rax, rax
    js .fail
    mov rcx, [rel t_sv + 8]
    mov [rcx + rbx * 4], eax
    add [rel t_sv], rax
    mov rax, [rel t_ref_wlen]
    add [rel t_walk_used], rax
    inc rbx
    jmp .loop
.end:
    mov rax, rbx
    jmp .out
.fail:
    mov rax, -1
.out:
    FN_EPILOGUE 0

; fill_pattern(rdi=dst, rsi=len, edx=seed) : dst[i] = seed + i*13
fill_pattern:
    xor ecx, ecx
.l:
    cmp rcx, rsi
    jae .d
    imul eax, ecx, 13
    add eax, edx
    mov [rdi + rcx], al
    inc rcx
    jmp .l
.d:
    ret

; slot(rdi=index) -> rax = slot*
slot:
    mov rsi, rdi
    lea rdi, [rel t_q]
    jmp reenc_tx_slot_at

%macro ABI_SETUP 0
    mov rbx, 0x1111111111111111
    mov r12, 0x2222222222222222
    mov r13, 0x3333333333333333
    mov r14, 0x4444444444444444
    mov r15, 0x5555555555555555
%endmacro

; ABI_CHECK: compare callee-saved registers, count mismatches
%macro ABI_CHECK 0
    mov [rel t_abi_rax], rax
    mov rax, 0x1111111111111111
    cmp rbx, rax
    je %%a
    inc qword [rel t_abi_bad]
%%a:
    mov rax, 0x2222222222222222
    cmp r12, rax
    je %%b
    inc qword [rel t_abi_bad]
%%b:
    mov rax, 0x3333333333333333
    cmp r13, rax
    je %%c
    inc qword [rel t_abi_bad]
%%c:
    mov rax, 0x4444444444444444
    cmp r14, rax
    je %%d
    inc qword [rel t_abi_bad]
%%d:
    mov rax, 0x5555555555555555
    cmp r15, rax
    je %%e
    inc qword [rel t_abi_bad]
%%e:
    mov rax, [rel t_abi_rax]
%endmacro

; ============================================================================
; Assertion shorthands and shared fixtures
; ============================================================================
%macro EQ32 2
    mov edx, [%1]
    ASSERT_EQ rdx, %2
%endmacro
%macro EQ64 2
    mov rdx, [%1]
    ASSERT_EQ rdx, %2
%endmacro
%macro MEMEQ 3
    lea r8, [rel %1]
    lea r9, [rel %2]
    ASSERT_MEM_EQ r8, r9, %3
%endmacro
%macro SETUP 0
    mov edi, 65536
    xor esi, esi
    call setup
%endmacro
%macro RELAY 0
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_relay_step
%endmacro
%macro DECRYPT_ALL 0
    mov qword [rel t_walk_max], 0
    lea rdi, [rel t_out]
    mov rsi, [rel t_out_len]
    lea rdx, [rel t_km_b]
    xor ecx, ecx
    lea r8, [rel t_ptout]
    lea r9, [rel t_lens]
    call stream_decrypt
%endmacro
%define BR(f)  rel t_bridge + reenc_bridge. %+ f
%define ST(f)  rel t_bridge + reenc_bridge.stats + reenc_stats. %+ f
%define TXK(f) rel t_bridge + reenc_bridge.tx_key + aegis_key_material. %+ f

section .rodata
_s_aegis:       db "AegisWS reencrypt"
_s_badclose:    db 0x03, 0xED
_s_alert_cn:    db 1, 0
_s_alert_fat:   db 2, 40
_s_ccs:         db 0x14, 3, 3, 0, 1, 1
_s_ku_notreq:   db 24, 0, 0, 1, 0
_s_close1007:   db 0x88, 2, 0x03, 0xEF
_s_close1008:   db 0x88, 2, 0x03, 0xF0
_s_close1009:   db 0x88, 2, 0x03, 0xF1
_s_abc:         db "abc"
_s_padme:       db "pad me"
; WS header cases: avail, require_mask, allow_rsv1, expected, length, bytes
%macro WSCASE 5+
    db %1, %2, %3, %4, (%%e - %%s)
%%s: db %5
%%e:
%endmacro
_ws_cases:
    WSCASE 11, 1, 0, 6,  0x81, 0x85, 0x37, 0xFA, 0x21, 0x3D, 0x7F, 0x9F, 0x4D, 0x51, 0x58
    WSCASE 7,  1, 0, -7, 0x81, 0x05, 0x48, 0x65, 0x6C, 0x6C, 0x6F
    WSCASE 7,  0, 0, 2,  0x81, 0x05, 0x48, 0x65, 0x6C, 0x6C, 0x6F
    WSCASE 1,  0, 0, -3, 0x81
    WSCASE 5,  1, 0, -3, 0x81, 0x85, 0x37, 0xFA, 0x21
    WSCASE 3,  0, 0, -3, 0x82, 0x7E, 0x01
    WSCASE 2,  0, 0, -7, 0xC1, 0x00
    WSCASE 2,  0, 1, 2,  0xC1, 0x00
    WSCASE 2,  0, 1, -7, 0xC9, 0x00
    WSCASE 2,  0, 0, -7, 0xA1, 0x00
    WSCASE 2,  0, 0, -7, 0x09, 0x00
    WSCASE 4,  0, 0, -7, 0x89, 0x7E, 0x00, 0x80
    WSCASE 4,  0, 0, -7, 0x82, 0x7E, 0x00, 0x05
    WSCASE 2,  0, 0, -7, 0x83, 0x00
    WSCASE 10, 0, 0, -7, 0x82, 0x7F, 0x80, 0, 0, 0, 0, 0, 0, 1
    WSCASE 4,  0, 0, 4,  0x82, 0x7E, 0x00, 0x7E
_ws_cases_n equ 16

section .bss
t_src:          resb 65536
t_pat:          resb 65536
    alignb 8

section .text

; relay_frame(rdi=payload, rsi=len, edx=opcode) -> rax = relay_step(bridge, 0)
;   masked single-record WS frame (key 37 FA 21 3D), pushed and relayed
relay_frame:
    FN_PROLOGUE 0
    mov rcx, rdi
    mov r8, rsi
    lea rdi, [rel t_src]
    mov esi, 1
    mov r9d, 0x3D21FA37
    call ws_build
    lea rdi, [rel t_src]
    mov rsi, rax
    call rx_push
    RELAY
    FN_EPILOGUE 0

; ws_try(rdi=bytes, rsi=avail, edx=require_mask, ecx=allow_rsv1) -> parse result
ws_try:
    lea r8, [rel t_meta]
    jmp reenc_ws_parse_hdr

; ws_enc(rdi=out, esi=fin, edx=opcode, ecx=masked, r8d=key, r9=len) -> hdr_len
ws_enc:
    FN_PROLOGUE 0
    mov r10, r9
    mov r11d, r8d
    mov r8d, edx
    mov edx, esi
    mov r9d, ecx
    xor ecx, ecx
    mov esi, 16
    push r10
    push r11
    call reenc_ws_encode_hdr
    add rsp, 16
    FN_EPILOGUE 0

; seal_pat(rdi=len, esi=seed) -> rax = seal() of a patterned record
seal_pat:
    FN_PROLOGUE 0
    mov r12, rdi
    mov edx, esi
    lea rdi, [rel t_tmp1]
    mov rsi, r12
    call fill_pattern
    lea rdi, [rel t_tmp1]
    mov rsi, r12
    call seal
    FN_EPILOGUE 0

; is_zero(rdi=ptr, rsi=len) -> rax = 1 if all bytes are zero
is_zero:
    xor eax, eax
    xor ecx, ecx
.l:
    cmp rcx, rsi
    jae .z
    or al, [rdi + rcx]
    inc rcx
    jmp .l
.z:
    test al, al
    setz al
    movzx eax, al
    ret

; ============================================================================
; 1. metadata, 2. lifecycle
; ============================================================================
test_info:
    FN_PROLOGUE 0
    call reencrypt_component_info
    mov rdi, [rax + aegis_component_info.name_ptr]
    lea rsi, [rel _s_reencrypt]
    mov edx, 10
    call aegis_memcmp
    ASSERT_EQ rax, 0
    call reencrypt_bridge_size
    ASSERT_EQ rax, 1984
    call reencrypt_tx_queue_size
    ASSERT_EQ rax, 128
    call reencrypt_tx_slot_size
    ASSERT_EQ rax, 64
    call reencrypt_stats_size
    ASSERT_EQ rax, 128
    call reencrypt_capabilities
    and eax, (REENC_CAP_EPOCH_MIGRATE | REENC_CAP_AUTO_REKEY | REENC_CAP_STREAM_RELAY)
    ASSERT_EQ rax, (REENC_CAP_EPOCH_MIGRATE | REENC_CAP_AUTO_REKEY | REENC_CAP_STREAM_RELAY)
    call reencrypt_verify_layout
    ASSERT_EQ rax, 0
    call reencrypt_version_string
    ASSERT_NE rax, 0
    FN_EPILOGUE 0

test_lifecycle:
    FN_PROLOGUE 0
    xor edi, edi
    xor esi, esi
    call reenc_bridge_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    SETUP
    EQ32 BR(state), REENC_STATE_READY
    EQ32 BR(magic), REENC_MAGIC
    EQ64 BR(flags), REENC_DEFAULT_FLAGS
    EQ64 TXK(seq_limit), REENC_DEFAULT_SEQ_LIMIT
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_rxring]
    xor edx, edx
    lea rcx, [rel t_q]
    lea r8, [rel t_work]
    mov r9d, 1000                   ; work buffer below 3 regions
    call reenc_bridge_bind_rings
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel t_bridge]
    xor esi, esi
    xor edx, edx
    xor ecx, ecx
    xor r8d, r8d
    call reenc_bridge_bind_vtables
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    mov dword [rel t_km_x + aegis_key_material.cipher_id], 7
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_x]
    xor edx, edx
    call reenc_bridge_set_keys
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED
    lea rdi, [rel t_bridge]
    mov esi, 5000
    call reenc_bridge_set_tls_pad
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel t_bridge]
    call reenc_validate_bridge
    ASSERT_EQ rax, 0
    lea rdi, [rel t_bridge]
    call reenc_bridge_destroy
    ASSERT_EQ rax, 0
    EQ32 BR(state), REENC_STATE_CLOSED
    lea rdi, [rel t_bridge + reenc_bridge.tx_key]
    mov esi, AEGIS_KEY_MATERIAL_SIZE
    call is_zero
    ASSERT_EQ rax, 1
    lea rdi, [rel t_bridge]
    call reenc_validate_bridge
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; 3. nonce / header / inner plaintext
; ============================================================================
test_tls_codecs:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_km_a]
    xor esi, esi
    lea rdx, [rel t_nonce]
    call reenc_build_tls_nonce
    ASSERT_EQ rax, 0
    MEMEQ t_nonce, v_iv_a, 12
    lea rdi, [rel t_km_a]
    mov esi, 1
    lea rdx, [rel t_nonce]
    call reenc_build_tls_nonce
    MEMEQ t_nonce, v_nonce_s1, 12
    lea rdi, [rel t_km_a]
    mov rsi, 0x0102030405060708
    lea rdx, [rel t_nonce]
    call reenc_build_tls_nonce
    MEMEQ t_nonce, v_nonce_big, 12
    lea rdi, [rel t_km_a]
    xor esi, esi
    xor edx, edx
    call reenc_build_tls_nonce
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    lea rdi, [rel t_hdrbuf]
    mov esi, 23
    mov edx, 0x1234
    call reenc_encode_tls_hdr
    ASSERT_EQ rax, 0
    MEMEQ t_hdrbuf, v_hdr_enc, 5
    lea rdi, [rel t_hdrbuf]
    mov esi, 23
    mov edx, 0x4101
    call reenc_encode_tls_hdr
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW
    lea rdi, [rel t_hdrbuf]
    lea rsi, [rel t_sv]
    lea rdx, [rel t_sv + 8]
    lea rcx, [rel t_sv + 16]
    call reenc_parse_tls_hdr
    ASSERT_EQ rax, 0
    movzx eax, byte [rel t_sv]
    ASSERT_EQ rax, 23
    movzx eax, word [rel t_sv + 8]
    ASSERT_EQ rax, 0x0303
    EQ32 rel t_sv + 16, 0x1234
    mov byte [rel t_hdrbuf + 2], 4
    lea rdi, [rel t_hdrbuf]
    xor esi, esi
    xor edx, edx
    xor ecx, ecx
    call reenc_parse_tls_hdr
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov byte [rel t_hdrbuf + 2], 3
    mov word [rel t_hdrbuf + 3], 0x0141
    lea rdi, [rel t_hdrbuf]
    xor esi, esi
    xor edx, edx
    xor ecx, ecx
    call reenc_parse_tls_hdr
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW

    ; TLSInnerPlaintext
    lea rdi, [rel _s_abc]
    mov esi, 3
    mov edx, 23
    mov ecx, 4
    lea r8, [rel t_tmp2]
    mov r9d, 64
    call reenc_build_inner_pt
    ASSERT_EQ rax, 8
    MEMEQ t_tmp2, v_inner_abc_pad4, 8
    lea rdi, [rel t_tmp2]           ; in place, same bytes
    mov esi, 3
    mov edx, 23
    mov ecx, 4
    lea r8, [rel t_tmp2]
    mov r9d, 64
    call reenc_build_inner_pt
    ASSERT_EQ rax, 8
    lea rdi, [rel t_tmp2]
    mov esi, 16384
    mov edx, 23
    xor ecx, ecx
    lea r8, [rel t_tmp1]
    mov r9d, 65536
    call reenc_build_inner_pt
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW
    lea rdi, [rel v_inner_zero_tail]
    mov esi, 4
    lea rdx, [rel t_sv]
    lea rcx, [rel t_sv + 8]
    call reenc_unwrap_inner_pt
    ASSERT_EQ rax, 0
    movzx eax, byte [rel t_sv]
    ASSERT_EQ rax, 22
    EQ64 rel t_sv + 8, 3
    lea rdi, [rel t_tmp1]
    mov qword [rdi], 0
    mov esi, 5
    lea rdx, [rel t_sv]
    lea rcx, [rel t_sv + 8]
    call reenc_unwrap_inner_pt
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

; ============================================================================
; 4. WebSocket header codec and SSE2 masking
; ============================================================================
test_ws_codec:
    FN_PROLOGUE 0
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 1
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 5
    call ws_enc
    ASSERT_EQ rax, 2
    MEMEQ t_hdrbuf, v_ws_hello_unmasked, 2
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 125
    call ws_enc
    MEMEQ t_hdrbuf, v_ws_len125, 2
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 126
    call ws_enc
    ASSERT_EQ rax, 4
    MEMEQ t_hdrbuf, v_ws_len126, 4
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 65535
    call ws_enc
    MEMEQ t_hdrbuf, v_ws_len65535, 4
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 65536
    call ws_enc
    ASSERT_EQ rax, 10
    MEMEQ t_hdrbuf, v_ws_len65536, 10
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, 2
    mov ecx, 1
    mov r8d, 0x3D21FA37
    mov r9d, 300
    call ws_enc
    ASSERT_EQ rax, 8
    MEMEQ t_hdrbuf, v_ws_bin300_masked, 8
    lea rdi, [rel t_hdrbuf]
    mov esi, 1
    mov edx, WS_OP_CLOSE
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 126
    call ws_enc
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel t_hdrbuf]
    xor esi, esi
    mov edx, WS_OP_PING
    xor ecx, ecx
    xor r8d, r8d
    mov r9d, 2
    call ws_enc
    ASSERT_EQ rax, AEGIS_ERR_INVAL

    lea r12, [rel _ws_cases]
    mov r13d, _ws_cases_n
.case:
    movzx esi, byte [r12]
    movzx edx, byte [r12 + 1]
    movzx ecx, byte [r12 + 2]
    movsx r14, byte [r12 + 3]
    movzx r15d, byte [r12 + 4]
    lea rdi, [r12 + 5]
    call ws_try
    ASSERT_EQ rax, r14
    lea r12, [r12 + r15 + 5]
    dec r13d
    jnz .case
    lea rdi, [rel v_ws_hello_masked]
    mov esi, 11
    mov edx, 1
    xor ecx, ecx
    call ws_try
    movzx eax, byte [rel t_meta + reenc_ws_meta.opcode]
    ASSERT_EQ rax, 1
    movzx eax, byte [rel t_meta + reenc_ws_meta.masked]
    ASSERT_EQ rax, 1
    EQ64 rel t_meta + reenc_ws_meta.payload_len, 5
    EQ32 rel t_meta + reenc_ws_meta.mask_key, 0x3D21FA37
    FN_EPILOGUE 0

test_sse2_mask:
    FN_PROLOGUE 0
    lea rdi, [rel t_ptout]
    mov esi, 160
    mov edx, 5
    call fill_pattern               ; pristine pattern
    xor r12d, r12d                  ; offset
.off:
    xor r13d, r13d                  ; len
.len:
    xor r14d, r14d                  ; phase
.ph:
    lea rdi, [rel t_tmp1]
    lea rsi, [rel t_ptout]
    mov edx, 160
    call aegis_memcpy
    lea rdi, [rel t_tmp2]
    lea rsi, [rel t_ptout]
    mov edx, 160
    call aegis_memcpy
    lea rax, [rel t_tmp2]
    add rax, r12
    xor ecx, ecx
.ref:
    cmp rcx, r13
    jae .run
    lea edx, [r14 + rcx]
    and edx, 3
    lea r8, [rel _mask_k3]
    mov dl, [r8 + rdx]
    xor [rax + rcx], dl
    inc rcx
    jmp .ref
.run:
    lea rdi, [rel t_tmp1]
    add rdi, r12
    mov rsi, r13
    mov edx, 0xEFBEADDE
    mov ecx, r14d
    call reenc_ws_sse2_mask
    lea ecx, [r14 + r13]
    and ecx, 3
    ASSERT_EQ rax, rcx
    lea rdi, [rel t_tmp1]
    lea rsi, [rel t_tmp2]
    mov edx, 160
    call aegis_memcmp               ; also proves no out-of-range write
    ASSERT_EQ rax, 0
    inc r14d
    cmp r14d, 4
    jb .ph
    inc r13d
    cmp r13d, 71
    jb .len
    inc r12d
    cmp r12d, 16
    jb .off

    ; RFC 6455 section 5.7 "Hello" and chunked phase continuity
    lea rdi, [rel t_tmp1]
    lea rsi, [rel _s_hello]
    mov edx, 5
    call aegis_memcpy
    lea rdi, [rel t_tmp1]
    mov esi, 2
    mov edx, 0x3D21FA37
    xor ecx, ecx
    call reenc_ws_sse2_mask
    ASSERT_EQ rax, 2
    lea rdi, [rel t_tmp1 + 2]
    mov esi, 3
    mov edx, 0x3D21FA37
    mov ecx, 2
    call reenc_ws_sse2_mask
    ASSERT_EQ rax, 1
    lea r8, [rel t_tmp1]
    lea r9, [rel v_ws_hello_masked + 6]
    ASSERT_MEM_EQ r8, r9, 5
    FN_EPILOGUE 0

test_iov:
    FN_PROLOGUE 0
    lea rdi, [rel t_tmp1]
    mov esi, 64
    mov edx, 9
    call fill_pattern
    lea rdi, [rel t_iovs]
    lea rax, [rel t_tmp1]
    mov [rdi + 0], rax
    mov qword [rdi + 8], 5
    lea rax, [rel t_tmp1 + 16]
    mov [rdi + 24], rax
    mov qword [rdi + 32], 0
    lea rax, [rel t_tmp1 + 32]
    mov [rdi + 48], rax
    mov qword [rdi + 56], 7
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_iovs]
    mov edx, 3
    call reenc_iov_init
    ASSERT_EQ rax, 0
    lea rdi, [rel t_iovvec]
    call reenc_iov_total_len
    ASSERT_EQ rax, 12
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_tmp2]
    mov edx, 4
    call reenc_iov_copy_out
    ASSERT_EQ rax, 4
    lea rdi, [rel t_iovvec]
    call reenc_iov_remaining
    ASSERT_EQ rax, 8
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_tmp2 + 4]
    mov edx, 100
    call reenc_iov_copy_out
    ASSERT_EQ rax, 8
    movzx eax, byte [rel t_tmp2 + 4]
    movzx ecx, byte [rel t_tmp1 + 4]
    ASSERT_EQ rax, rcx
    movzx eax, byte [rel t_tmp2 + 5]
    movzx ecx, byte [rel t_tmp1 + 32]
    ASSERT_EQ rax, rcx
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_tmp2 + 64]
    mov edx, 11
    call reenc_iov_linearize
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_tmp2 + 64]
    mov edx, 64
    call reenc_iov_linearize
    ASSERT_EQ rax, 12
    lea r8, [rel t_tmp2 + 64]
    lea r9, [rel t_tmp2]
    ASSERT_MEM_EQ r8, r9, 12
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_iovs]
    mov edx, 17
    call reenc_iov_init
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
; ============================================================================
; 5. sealing, drain, wraparound, backpressure
; ============================================================================
test_seal_golden:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel _s_aegis]
    mov edx, 17
    mov ecx, 23
    xor r8d, r8d
    call reenc_tx_seal_record
    ASSERT_EQ rax, 39
    mov edi, 0
    call slot
    mov r12, rax
    EQ64 r12 + reenc_tx_slot.seq_assigned, 0
    EQ64 r12 + reenc_tx_slot.wire_len, 39
    EQ64 r12 + reenc_tx_slot.plain_len, 17
    EQ32 r12 + reenc_tx_slot.state, REENC_SLOT_SEALED
    EQ32 r12 + reenc_tx_slot.cipher_id, 1
    EQ32 r12 + reenc_tx_slot.ws_flags, ((23 << 8) | REENC_SLOT_FLAG_PLAIN_RING)
    EQ64 TXK(seq), 1
    EQ64 TXK(bytes_used), 17
    EQ64 ST(records_out), 1
    call drain_all
    ASSERT_EQ rax, 39
    MEMEQ t_out, v_wire_b_s0, 39
    EQ64 ST(bytes_out_ct), 39
    EQ64 rel t_q + reenc_tx_queue.count, 0
    EQ64 rel t_plainring + aegis_ring.count, 0
    EQ64 rel t_q + reenc_tx_queue.total_committed, 39
    ; padded record under an AES-id key at seq 5
    lea rdi, [rel t_bridge]
    mov esi, 3
    call reenc_bridge_set_tls_pad
    mov dword [rel t_km_c + aegis_key_material.seq], 5
    lea rdi, [rel t_bridge]
    xor esi, esi
    lea rdx, [rel t_km_c]
    call reenc_bridge_set_keys
    lea rdi, [rel t_bridge]
    lea rsi, [rel _s_padme]
    mov edx, 6
    mov ecx, 23
    xor r8d, r8d
    call reenc_tx_seal_record
    ASSERT_EQ rax, 31
    call drain_all
    lea r8, [rel t_out + 39]
    lea r9, [rel v_wire_c_s5_pad3]
    ASSERT_MEM_EQ r8, r9, 31
    ; KeyUpdate handshake record (RFC 8446 section 4.6.3)
    SETUP
    lea rdi, [rel t_bridge]
    mov esi, 1
    call reenc_tx_seal_key_update
    ASSERT_EQ rax, 27
    call drain_all
    MEMEQ t_out, v_wire_hs, 27
    ; error paths leave no trace
    lea rdi, [rel t_bridge]
    xor esi, esi
    mov edx, 16384
    mov ecx, 23
    xor r8d, r8d
    call reenc_tx_seal_record
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_tmp1]
    mov edx, 16384
    mov ecx, 23
    xor r8d, r8d
    call reenc_tx_seal_record
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_tmp1]
    mov edx, 4
    xor ecx, ecx
    xor r8d, r8d
    call reenc_tx_seal_record
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    EQ64 TXK(seq), 1
    mov qword [rel t_bridge + reenc_bridge.tx_key + aegis_key_material.seq_limit], 1
    mov edi, 4
    xor esi, esi
    call seal_pat
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT
    mov qword [rel t_q + reenc_tx_queue.plain_ring], 0
    mov qword [rel t_bridge + reenc_bridge.tx_key + aegis_key_material.seq_limit], 0
    mov edi, 4
    xor esi, esi
    call seal_pat
    ASSERT_EQ rax, AEGIS_ERR_BAD_STATE
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_tmp1]
    mov edx, 4
    mov ecx, 23
    mov r8d, REENC_SLOT_FLAG_EXT_PLAIN
    call reenc_tx_seal_record
    ASSERT_EQ rax, 26
    ; hygiene: inner plaintext staging is scrubbed after sealing
    lea rdi, [rel t_work]
    mov esi, 64
    call is_zero
    ASSERT_EQ rax, 1
    FN_EPILOGUE 0

test_ring_wrap:
    FN_PROLOGUE 0
    mov edi, 128
    xor esi, esi
    call setup
    xor r12d, r12d
.fill:
    mov edi, 20
    mov esi, r12d
    call seal_pat
    ASSERT_EQ rax, 42
    inc r12d
    cmp r12d, 3
    jb .fill
    mov edi, 20
    mov esi, 3
    call seal_pat
    ASSERT_EQ rax, AEGIS_ERR_BACKPRESSURE
    EQ64 TXK(seq), 3
    EQ64 rel t_plainring + aegis_ring.count, 60
    mov edi, 10
    call drain_n
    mov edi, 0
    call slot
    EQ64 rax + reenc_tx_slot.drained_bytes, 10
    EQ32 rax + reenc_tx_slot.state, REENC_SLOT_PARTIAL_DRAIN
    EQ64 rel t_q + reenc_tx_queue.count, 3
    mov edi, 20
    mov esi, 3
    call seal_pat
    ASSERT_EQ rax, AEGIS_ERR_BACKPRESSURE   ; 116 + 42 > 128 until a record leaves
    mov edi, 40
    call drain_n
    EQ64 rel t_q + reenc_tx_queue.count, 2
    mov edi, 20
    mov esi, 3
    call seal_pat                   ; tail 126 -> record straddles the physical end
    ASSERT_EQ rax, 42
    mov edi, 2
    call slot
    EQ64 rax + reenc_tx_slot.ring_offset, 126
    call drain_all
    ASSERT_EQ rax, 118
    EQ64 rel t_out_len, 168
    mov qword [rel t_walk_max], 0
    lea rdi, [rel t_out]
    mov esi, 168
    lea rdx, [rel t_km_b]
    xor ecx, ecx
    lea r8, [rel t_ptout]
    lea r9, [rel t_lens]
    call stream_decrypt
    ASSERT_EQ rax, 4
    xor r12d, r12d
.chk:
    lea rdi, [rel t_tmp2]
    mov esi, 20
    mov edx, r12d
    call fill_pattern
    imul rax, r12, 20
    lea r8, [rel t_ptout]
    add r8, rax
    lea r9, [rel t_tmp2]
    ASSERT_MEM_EQ r8, r9, 20
    inc r12d
    cmp r12d, 4
    jb .chk
    ; descriptor exhaustion
    SETUP
    xor r12d, r12d
.slots:
    mov edi, 1
    mov esi, r12d
    call seal_pat
    ASSERT_GE rax, 0
    inc r12d
    cmp r12d, 64
    jb .slots
    mov edi, 1
    xor esi, esi
    call seal_pat
    ASSERT_EQ rax, AEGIS_ERR_AGAIN
    lea rdi, [rel t_q]
    call reenc_tx_queue_avail_slots
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; ============================================================================
; 6. epoch / cipher migration
; ============================================================================
test_migrate_partial:
    FN_PROLOGUE 0
    SETUP
    xor r12d, r12d
.seal:
    lea edi, [r12 + 10]
    mov esi, r12d
    call seal_pat
    inc r12d
    cmp r12d, 5
    jb .seal
    mov edi, 0
    call slot
    mov rdi, [rax + reenc_tx_slot.wire_len]
    add rdi, 7                      ; record 0 whole + 7 bytes of record 1
    call drain_n
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_c]
    call reenc_epoch_migrate
    ASSERT_EQ rax, 3
    EQ32 TXK(cipher_id), 2
    EQ32 TXK(epoch), 1
    EQ64 ST(frames_resealed), 3
    EQ64 ST(epoch_transitions), 1
    EQ64 ST(cipher_switches), 1
    EQ64 TXK(bytes_used), 39
    EQ64 rel t_q + reenc_tx_queue.count, 4
    EQ64 rel t_q + reenc_tx_queue.total_resealed, 3
    mov edi, 0
    call slot
    EQ32 rax + reenc_tx_slot.epoch_id, 0
    EQ32 rax + reenc_tx_slot.state, REENC_SLOT_PARTIAL_DRAIN
    mov edi, 1
    call slot
    mov r12, [rax + reenc_tx_slot.seq_assigned]
    EQ32 rax + reenc_tx_slot.epoch_id, 1
    EQ32 rax + reenc_tx_slot.cipher_id, 2
    mov edi, 2
    call slot
    lea rcx, [r12 + 1]
    EQ64 rax + reenc_tx_slot.seq_assigned, rcx
    mov edi, 3
    call slot
    lea rcx, [r12 + 2]
    EQ64 rax + reenc_tx_slot.seq_assigned, rcx
    EQ32 rel t_bridge + reenc_bridge.retired_slots + reenc_key_slot.slot_state, REENC_KEY_RETIRED
    EQ32 rel t_bridge + reenc_bridge.retired_slots + reenc_key_slot.drain_refcnt, 1
    EQ64 ST(keys_retired), 1
    call drain_all
    ; old epoch: records 0 and 1 under KB; new epoch: FIFO records 2..4 under KC
    mov qword [rel t_walk_max], 2
    lea rdi, [rel t_out]
    mov rsi, [rel t_out_len]
    lea rdx, [rel t_km_b]
    xor ecx, ecx
    lea r8, [rel t_ptout]
    lea r9, [rel t_lens]
    call stream_decrypt
    ASSERT_EQ rax, 2
    mov r13, [rel t_walk_used]
    mov qword [rel t_walk_max], 0
    lea rdi, [rel t_out]
    add rdi, r13
    mov rsi, [rel t_out_len]
    sub rsi, r13
    lea rdx, [rel t_km_c]
    mov rcx, r12
    lea r8, [rel t_ptout + 21]
    lea r9, [rel t_lens + 8]
    call stream_decrypt
    ASSERT_EQ rax, 3
    xor r13d, r13d
    lea r14, [rel t_ptout]
.fifo:
    lea r15d, [r13 + 10]
    lea rdi, [rel t_tmp2]
    mov rsi, r15
    mov edx, r13d
    call fill_pattern
    lea r8, [rel t_tmp2]
    ASSERT_MEM_EQ r14, r8, r15
    add r14, r15
    inc r13d
    cmp r13d, 5
    jb .fifo
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_audit_verify_zeroized
    ASSERT_EQ rax, 1
    EQ64 ST(keys_zeroized), 1
    EQ32 BR(retired_count), 0
    ; plaintext copies used for re-sealing are scrubbed from work region R2
    lea rdi, [rel t_work + 2 * REENC_WORK_REGION]
    mov esi, 64
    call is_zero
    ASSERT_EQ rax, 1
    FN_EPILOGUE 0

test_migrate_pinned:
    FN_PROLOGUE 0
    SETUP
    mov edi, 12
    xor esi, esi
    call seal_pat
    mov edi, 13
    mov esi, 1
    call seal_pat
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_tx_seal_key_update
    mov edi, 14
    mov esi, 3
    call seal_pat
    mov edi, 15
    mov esi, 4
    call seal_pat
    lea rdi, [rel t_bridge]
    mov esi, 2
    lea rdx, [rel v_key_c]
    lea rcx, [rel v_iv_c]
    call reenc_epoch_cipher_switch
    ASSERT_EQ rax, 2                ; KeyUpdate + records before it stay on epoch 0
    mov edi, 2
    call slot
    EQ32 rax + reenc_tx_slot.epoch_id, 0
    mov edi, 3
    call slot
    EQ32 rax + reenc_tx_slot.epoch_id, 1
    EQ32 rel t_bridge + reenc_bridge.retired_slots + reenc_key_slot.drain_refcnt, 3
    call drain_all
    mov qword [rel t_walk_max], 3
    lea rdi, [rel t_out]
    mov rsi, [rel t_out_len]
    lea rdx, [rel t_km_b]
    xor ecx, ecx
    lea r8, [rel t_ptout]
    lea r9, [rel t_lens]
    call stream_decrypt
    ASSERT_EQ rax, 3
    EQ64 rel t_ref_ct, 22
    EQ64 ST(keys_zeroized), 1
    FN_EPILOGUE 0

test_epoch_derive:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel v_secret]
    lea rdx, [rel t_tmp1]
    call reenc_epoch_next_secret
    ASSERT_EQ rax, 0
    MEMEQ t_tmp1, v_next_secret, 32
    lea rdi, [rel t_bridge]
    lea rsi, [rel v_secret]
    xor edx, edx
    call reenc_epoch_key_update
    ASSERT_EQ rax, 0
    EQ32 TXK(cipher_id), 1
    EQ32 TXK(epoch), 1
    MEMEQ t_bridge + reenc_bridge.tx_key + aegis_key_material.key, v_derived_key_chacha, 32
    MEMEQ t_bridge + reenc_bridge.tx_key + aegis_key_material.iv, v_derived_iv, 12
    lea rdi, [rel t_bridge]
    lea rsi, [rel v_secret]
    mov edx, 2
    call reenc_epoch_key_update
    EQ32 TXK(cipher_id), 2
    MEMEQ t_bridge + reenc_bridge.tx_key + aegis_key_material.key, v_derived_key_aes, 16
    lea rdi, [rel t_bridge + reenc_bridge.tx_key + aegis_key_material.key + 16]
    mov esi, 16
    call is_zero
    ASSERT_EQ rax, 1
    lea rdi, [rel t_bridge]
    mov esi, 9
    lea rdx, [rel v_key_a]
    lea rcx, [rel v_iv_a]
    call reenc_epoch_cipher_switch
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_x]
    call reenc_epoch_migrate
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED    ; km_x carries cipher id 0
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_epoch_migrate
    ASSERT_EQ rax, AEGIS_ERR_INVAL
    mov qword [rel t_bridge + reenc_bridge.hash_vt], 0
    lea rdi, [rel t_bridge]
    lea rsi, [rel v_secret]
    xor edx, edx
    call reenc_epoch_key_update
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED
    ; empty-queue migrations recycle retired-key slots (zeroized at once)
    mov r12d, 10
.again:
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_c]
    call reenc_epoch_migrate
    ASSERT_EQ rax, 0
    dec r12d
    jnz .again
    EQ32 BR(retired_count), 0
    FN_EPILOGUE 0

; ============================================================================
; 7. streaming relay (Session A ChaCha-id -> Session B AES-id)
; ============================================================================
relay_setup_aes:
    FN_PROLOGUE 0
    call setup
    lea rdi, [rel t_bridge]
    xor esi, esi
    lea rdx, [rel t_km_c]
    call reenc_bridge_set_keys
    FN_EPILOGUE 0

test_relay_golden:
    FN_PROLOGUE 0
    mov edi, 65536
    mov esi, REENC_DEFAULT_FLAGS
    call relay_setup_aes
    lea rdi, [rel v_rx_hello]
    mov esi, v_rx_hello_len
    call rx_raw
    RELAY
    ASSERT_EQ rax, 1
    call drain_all
    ASSERT_EQ rax, 29
    MEMEQ t_out, v_tx_hello_c, 29
    EQ64 ST(records_in), 1
    EQ64 ST(bytes_in_pt), 11
    EQ64 ST(ws_frames_in), 1
    EQ64 ST(ws_frames_out), 1
    EQ64 rel t_bridge + reenc_bridge.rx_key + aegis_key_material.seq, 1
    EQ64 rel t_cnt_a_open, 1
    EQ64 rel t_cnt_b_seal, 1
    EQ64 rel t_cnt_a_seal, 0
    EQ64 rel t_cnt_b_open, 0
    lea rdi, [rel t_work + REENC_WORK_REGION]
    mov esi, (2 * REENC_WORK_REGION)
    call is_zero                    ; no plaintext frame left in work regions
    ASSERT_EQ rax, 1
    ; masked outbound (deterministic mixer key)
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS | REENC_FLAG_OUTBOUND_MASKED)
    call relay_setup_aes
    lea rdi, [rel v_rx_hello]
    mov esi, v_rx_hello_len
    call rx_raw
    RELAY
    call drain_all
    MEMEQ t_out, v_tx_hello_c_masked, 33
    lea rdi, [rel t_bridge]
    call reenc_next_mask_key
    mov r12d, [rel v_mask_key_2]
    ASSERT_EQ rax, r12
    FN_EPILOGUE 0

test_relay_fragments:
    FN_PROLOGUE 0
    SETUP
    ; TEXT "hel" (fin 0) + CONT "l" + CONT "o" (fin 1), each with its own mask key
    lea rdi, [rel t_src]
    xor esi, esi
    mov edx, WS_OP_TEXT
    lea rcx, [rel _s_hello]
    mov r8d, 3
    mov r9d, 0x3D21FA37
    call ws_build
    mov r12, rax
    lea rdi, [rel t_src]
    add rdi, r12
    xor esi, esi
    xor edx, edx
    lea rcx, [rel _s_hello + 3]
    mov r8d, 1
    mov r9d, 0x04030201
    call ws_build
    add r12, rax
    lea rdi, [rel t_src]
    add rdi, r12
    mov esi, 1
    xor edx, edx
    lea rcx, [rel _s_hello + 4]
    mov r8d, 1
    mov r9d, 0xEFBEADDE
    call ws_build
    add r12, rax
    ; one record: frame boundaries are preserved exactly
    lea rdi, [rel t_src]
    mov rsi, r12
    call rx_push
    RELAY
    ASSERT_EQ rax, 3
    mov edi, 3
    call drain_decode
    ASSERT_EQ rax, 3
    EQ32 rel t_lens, 5
    movzx eax, byte [rel t_ptout]
    ASSERT_EQ rax, 0x01
    movzx eax, byte [rel t_ptout + 5]
    ASSERT_EQ rax, 0x00
    movzx eax, byte [rel t_ptout + 8]
    ASSERT_EQ rax, 0x80
    movzx eax, byte [rel t_ptout + 10]
    ASSERT_EQ rax, 'o'
    ; same stream trickled in 1..3 byte records: frames may be cut finer, but the
    ; outbound message must stay well-formed (TEXT, CONT..., FIN only last)
    SETUP
    xor r13d, r13d                  ; position
    mov r15d, 1                     ; record size cycles 1,2,3
.feed:
    mov rbx, r12
    sub rbx, r13
    cmp rbx, r15
    cmova rbx, r15
    lea rdi, [rel t_src]
    add rdi, r13
    mov rsi, rbx
    call rx_push
    add r13, rbx
    RELAY
    ASSERT_GE rax, 0
    inc r15d
    cmp r15d, 4
    jb .nx
    mov r15d, 1
.nx:
    cmp r13, r12
    jb .feed
    xor edi, edi
    call drain_decode
    mov rbx, rax                    ; frames out
    ASSERT_GE rbx, 3
    xor r13d, r13d
    xor r15d, r15d                  ; payload bytes gathered
    lea r14, [rel t_ptout]
.frame:
    xor eax, eax
    test r13, r13
    jnz .not_first
    mov eax, WS_OP_TEXT
.not_first:
    lea rcx, [r13 + 1]
    cmp rcx, rbx
    jne .not_last
    or eax, 0x80
.not_last:
    movzx edx, byte [r14]
    ASSERT_EQ rdx, rax
    movzx edx, byte [r14 + 1]
    lea rdi, [rel t_tmp2]
    add rdi, r15
    lea rsi, [r14 + 2]
    add r15, rdx
    call aegis_memcpy
    lea rcx, [rel t_lens]
    mov eax, [rcx + r13 * 4]
    add r14, rax
    inc r13
    cmp r13, rbx
    jb .frame
    ASSERT_EQ r15, 5
    MEMEQ t_tmp2, _s_hello, 5
    FN_EPILOGUE 0

test_relay_big_split:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_pat]
    mov esi, 40000
    mov edx, 7
    call fill_pattern
    lea rdi, [rel t_src]
    mov esi, 1
    mov edx, WS_OP_BINARY
    lea rcx, [rel t_pat]
    mov r8d, 40000
    mov r9d, 0x3D21FA37
    call ws_build
    mov r12, rax                    ; 40010
    xor r13d, r13d
.push:
    mov rbx, r12
    sub rbx, r13
    cmp rbx, 16000
    jbe .go
    mov ebx, 16000
.go:
    lea rdi, [rel t_src]
    add rdi, r13
    mov rsi, rbx
    call rx_push
    add r13, rbx
    cmp r13, r12
    jb .push
    RELAY
    ASSERT_EQ rax, 1
    EQ64 ST(ws_frames_out), 3
    EQ64 ST(records_out), 3
    call drain_all
    DECRYPT_ALL
    ASSERT_EQ rax, 3
    mov eax, [rel t_lens]
    ASSERT_EQ rax, (4 + 15992)      ; greedy: each decrypted record is forwarded at once
    mov eax, [rel t_lens + 4]
    ASSERT_EQ rax, (4 + 16000)
    mov eax, [rel t_lens + 8]
    ASSERT_EQ rax, (4 + 8008)
    lea rdi, [rel t_ptout]
    movzx eax, byte [rdi]
    ASSERT_EQ rax, 0x02             ; BINARY, FIN=0
    movzx eax, byte [rdi + 4 + 15992]
    ASSERT_EQ rax, 0x00             ; CONT, FIN=0
    movzx eax, byte [rdi + 8 + 15992 + 16000]
    ASSERT_EQ rax, 0x80             ; CONT, FIN=1
    lea r8, [rdi + 4]
    lea r9, [rel t_pat]
    ASSERT_MEM_EQ r8, r9, 15992
    lea r8, [rdi + 12 + 15992 + 16000]
    lea r9, [rel t_pat + 31992]
    ASSERT_MEM_EQ r8, r9, 8008
    FN_EPILOGUE 0

; Zero-copy slice pipeline: one 40000-byte frame in three slices is re-framed
; into <= 16 KiB records (16370 + 16370 + 7260)
test_relay_iov_split:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_tmp2]
    mov esi, 40000
    mov edx, 3
    call fill_pattern
    lea rdi, [rel t_iovs]
    lea rax, [rel t_tmp2]
    mov [rdi + 0], rax
    mov qword [rdi + 8], 16384
    lea rax, [rel t_tmp2 + 16384]
    mov [rdi + 24], rax
    mov qword [rdi + 32], 16384
    lea rax, [rel t_tmp2 + 32768]
    mov [rdi + 48], rax
    mov qword [rdi + 56], 7232
    lea rdi, [rel t_iovvec]
    lea rsi, [rel t_iovs]
    mov edx, 3
    call reenc_iov_init
    mov byte [rel t_meta + reenc_ws_meta.fin], 1
    mov byte [rel t_meta + reenc_ws_meta.rsv], 0
    mov byte [rel t_meta + reenc_ws_meta.opcode], WS_OP_BINARY
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_iovvec]
    lea rdx, [rel t_meta]
    lea rcx, [rel t_flag_w]
    call reenc_relay_transcrypt_iov
    ASSERT_EQ rax, 40000
    EQ64 ST(ws_frames_out), 3
    EQ64 rel t_flag_w, 0
    call drain_all
    DECRYPT_ALL
    ASSERT_EQ rax, 3
    mov eax, [rel t_lens]
    ASSERT_EQ rax, (4 + REENC_MAX_CHUNK)
    mov eax, [rel t_lens + 8]
    ASSERT_EQ rax, (4 + 40000 - 2 * REENC_MAX_CHUNK)
    lea rdi, [rel t_ptout]
    movzx eax, byte [rdi]
    ASSERT_EQ rax, 0x02
    movzx eax, byte [rdi + 2 * (4 + REENC_MAX_CHUNK)]
    ASSERT_EQ rax, 0x80
    lea r8, [rdi + 2 * (4 + REENC_MAX_CHUNK) + 4]
    lea r9, [rel t_tmp2 + 2 * REENC_MAX_CHUNK]
    ASSERT_MEM_EQ r8, r9, 7260
    FN_EPILOGUE 0

test_relay_coalesce:
    FN_PROLOGUE 0
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS | REENC_FLAG_COALESCE_RECORDS)
    call setup
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_coal]
    mov edx, 4096
    call reenc_bridge_set_coalesce
    xor r12d, r12d                  ; stream length
    xor r13d, r13d
.mk:
    lea rdi, [rel t_src]
    add rdi, r12
    mov esi, 1
    mov edx, WS_OP_TEXT
    lea rcx, [rel _s_aegis]
    lea r8d, [r13 + 1]
    mov r9d, 0x3D21FA37
    call ws_build
    add r12, rax
    inc r13d
    cmp r13d, 5
    jb .mk
    lea rdi, [rel t_src]
    mov rsi, r12
    call rx_push
    RELAY
    ASSERT_EQ rax, 5
    EQ64 ST(records_out), 1
    EQ64 ST(ws_frames_out), 5
    call drain_all
    DECRYPT_ALL
    ASSERT_EQ rax, 1
    mov eax, [rel t_lens]
    ASSERT_EQ rax, 25               ; 5 frames of (2 + n) bytes, n = 1..5
    ; tiny coalesce buffer: three 32-byte frames -> two records
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS | REENC_FLAG_COALESCE_RECORDS)
    call setup
    lea rdi, [rel t_tmp2]
    mov esi, 'a'
    mov edx, 64
    call aegis_memset
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_coal]
    mov edx, 64
    call reenc_bridge_set_coalesce
    xor r12d, r12d
    xor r13d, r13d
.mk2:
    lea rdi, [rel t_src]
    add rdi, r12
    mov esi, 1
    mov edx, WS_OP_TEXT
    lea rcx, [rel t_tmp2]
    mov r8d, 30
    mov r9d, 0x3D21FA37
    call ws_build
    add r12, rax
    inc r13d
    cmp r13d, 3
    jb .mk2
    lea rdi, [rel t_src]
    mov rsi, r12
    call rx_push
    RELAY
    ASSERT_EQ rax, 3
    EQ64 ST(records_out), 2
    FN_EPILOGUE 0

test_relay_utf8_ctrl:
    FN_PROLOGUE 0
    ; valid message split in the middle of a code point
    SETUP
    lea rdi, [rel t_src]
    xor esi, esi
    mov edx, WS_OP_TEXT
    lea rcx, [rel v_utf8_msg]
    mov r8d, 2
    mov r9d, 0x3D21FA37
    call ws_build
    mov r12, rax
    lea rdi, [rel t_src]
    add rdi, r12
    mov esi, 1
    xor edx, edx
    lea rcx, [rel v_utf8_msg + 2]
    mov r8d, (v_utf8_msg_len - 2)
    mov r9d, 0x04030201
    call ws_build
    add r12, rax
    lea rdi, [rel t_src]
    mov rsi, r12
    call rx_push
    RELAY
    ASSERT_EQ rax, 2
    ; invalid bytes -> UTF8 error, bridge ERROR, Close 1007 sent to Session B
    SETUP
    lea rdi, [rel _utf8_bad]
    mov esi, 3
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_UTF8
    EQ32 BR(state), REENC_STATE_ERROR
    call drain_all
    lea rdi, [rel t_out]
    lea rsi, [rel t_km_b]
    xor edx, edx
    lea rcx, [rel t_ptout]
    call ref_open
    ASSERT_EQ rax, 4
    MEMEQ t_ptout, _s_close1007, 4
    ; truncated sequence at FIN
    SETUP
    lea rdi, [rel _utf8_trunc]
    mov esi, 2
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_UTF8
    ; ping is relayed, Close ends the relay
    SETUP
    lea rdi, [rel _s_hello]
    mov esi, 5
    mov edx, WS_OP_PING
    call relay_frame
    ASSERT_EQ rax, 1
    lea rdi, [rel _s_bye]
    mov esi, 5
    mov edx, WS_OP_CLOSE
    call relay_frame
    ASSERT_EQ rax, 1
    EQ32 BR(state), REENC_STATE_DRAINING
    RELAY
    ASSERT_EQ rax, AEGIS_ERR_CLOSED
    call drain_all
    ASSERT_EQ rax, 58               ; two records of 29 bytes
    EQ64 ST(ws_ctrl_frames), 2
    ; control frames dropped when not passed through
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS & ~REENC_FLAG_PASS_CTRL_FRAMES)
    call setup
    lea rdi, [rel _s_hello]
    mov esi, 5
    mov edx, WS_OP_PING
    call relay_frame
    ASSERT_EQ rax, 1
    lea rdi, [rel t_bridge]
    call reenc_tx_pending_bytes
    ASSERT_EQ rax, 0
    ; invalid Close status code, unmasked frame, orphan continuation
    SETUP
    lea rdi, [rel _s_badclose]
    mov esi, 2
    mov edx, WS_OP_CLOSE
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    SETUP
    lea rdi, [rel _s_hello]
    mov esi, 5
    xor edx, edx
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    SETUP
    lea rdi, [rel v_ws_hello_unmasked]
    mov esi, 7
    call rx_push
    RELAY
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

test_relay_resume:
    FN_PROLOGUE 0
    mov edi, 1024
    xor esi, esi
    call setup
    lea rdx, [rel t_pat]
    xor ecx, ecx
.asc:
    mov al, cl
    and al, 15
    add al, 'A'
    mov [rdx + rcx], al
    inc ecx
    cmp ecx, 300
    jb .asc
    xor r12d, r12d
.mk:
    lea rdi, [rel t_src]
    mov esi, 1
    mov edx, WS_OP_TEXT
    lea rcx, [rel t_pat]
    mov r8d, 300
    mov r9d, 0x3D21FA37
    call ws_build
    lea rdi, [rel t_src]
    mov rsi, rax
    call rx_push
    inc r12d
    cmp r12d, 6
    jb .mk
    RELAY
    ASSERT_EQ rax, 3                ; 3 * 326 bytes fit the 1024-byte ring
    RELAY
    ASSERT_EQ rax, AEGIS_ERR_BACKPRESSURE
    mov r12d, 3
    xor r13d, r13d
.loop:
    call drain_all
    RELAY
    test rax, rax
    jle .chk
    add r12, rax
.chk:
    inc r13d
    cmp r13d, 10
    jb .loop
    call drain_all
    ASSERT_EQ r12, 6
    DECRYPT_ALL
    ASSERT_EQ rax, 6                ; none lost, none duplicated, order kept
    xor r12d, r12d
.cmp:
    lea rcx, [rel t_lens]
    mov eax, [rcx + r12 * 4]
    ASSERT_EQ rax, 304
    imul rax, r12, 304
    lea r8, [rel t_ptout + 4]
    add r8, rax
    lea r9, [rel t_pat]
    ASSERT_MEM_EQ r8, r9, 300
    inc r12d
    cmp r12d, 6
    jb .cmp
    EQ64 ST(ws_frames_in), 6
    FN_EPILOGUE 0
; ============================================================================
; 8. policy transform: redaction, compression toggle, callbacks, UTF-8, Close
; ============================================================================
; drain_decode(rdi=n_records) -> rax = records decrypted from t_out under Session B's first key
drain_decode:
    FN_PROLOGUE 0
    mov [rel t_walk_max], rdi
    call drain_all
    lea rdi, [rel t_out]
    mov rsi, [rel t_out_len]
    lea rdx, [rel t_km_b]
    xor ecx, ecx
    lea r8, [rel t_ptout]
    lea r9, [rel t_lens]
    call stream_decrypt
    FN_EPILOGUE 0

test_policy:
    FN_PROLOGUE 0
    lea rdi, [rel v_redact_in]
    mov esi, v_redact_in_len
    lea rdx, [rel t_tmp1]
    mov ecx, 4096
    mov r8d, '*'
    lea r9, [rel t_sv]
    call reenc_policy_redact_headers
    ASSERT_EQ rax, v_redact_in_len
    MEMEQ t_tmp1, v_redact_out, v_redact_in_len
    EQ64 rel t_sv, v_redact_cnt
    lea rdi, [rel t_tmp1]           ; in place
    mov esi, v_redact_in_len
    lea rdx, [rel t_tmp1]
    mov ecx, 4096
    xor r8d, r8d
    xor r9d, r9d
    call reenc_policy_redact_headers
    MEMEQ t_tmp1, v_redact_out, v_redact_in_len
    lea rdi, [rel v_redact_in]
    mov esi, v_redact_in_len
    lea rdx, [rel t_tmp1]
    mov ecx, 8
    xor r8d, r8d
    xor r9d, r9d
    call reenc_policy_redact_headers
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW

    ; built-in bearer redaction inside the relay
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS | REENC_FLAG_REDACT_BEARER)
    call setup
    lea rdi, [rel _s_auth_msg]
    mov esi, 28
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, 1
    EQ64 ST(policy_redactions), 1
    mov edi, 1
    call drain_decode
    ASSERT_EQ rax, 1
    lea rdi, [rel t_tmp1]
    mov esi, '*'
    mov edx, 13
    call aegis_memset
    lea r8, [rel t_ptout + 17]      ; "Authorization: " is 15 bytes after the 2-byte header
    lea r9, [rel t_tmp1]
    ASSERT_MEM_EQ r8, r9, 13

    ; compression toggle: RSV1 set + payload converted, then reversed
    mov edi, 65536
    mov esi, (REENC_DEFAULT_FLAGS | REENC_FLAG_ALLOW_COMP_TOGGLE | REENC_FLAG_ALLOW_RSV1)
    call setup
    lea rdi, [rel t_bridge]
    lea rsi, [rel mock_compress]
    xor edx, edx
    xor ecx, ecx
    mov r8d, REENC_COMP_FORCE_COMPRESS
    call reenc_policy_set_compress_cb
    ASSERT_EQ rax, 0
    lea rdi, [rel _s_hello]
    mov esi, 5
    mov edx, WS_OP_BINARY
    call relay_frame
    ASSERT_EQ rax, 1
    mov byte [rel t_bridge + reenc_bridge.policy + reenc_policy_cfg.comp_mode], REENC_COMP_FORCE_DECOMPRESS
    lea rdi, [rel t_tmp2]
    mov byte [rdi], 0xCC
    lea rdi, [rel t_tmp2 + 1]
    lea rsi, [rel _s_hello]
    mov edx, 5
    call aegis_memcpy
    mov qword [rel t_ws_rsv], 4
    lea rdi, [rel t_tmp2]
    mov esi, 6
    mov edx, WS_OP_BINARY
    call relay_frame
    mov qword [rel t_ws_rsv], 0
    ASSERT_EQ rax, 1
    mov edi, 2
    call drain_decode
    ASSERT_EQ rax, 2
    movzx eax, byte [rel t_ptout]
    ASSERT_EQ rax, 0xC2             ; FIN | RSV1 | BINARY
    movzx eax, byte [rel t_ptout + 2]
    ASSERT_EQ rax, 0xCC
    movzx eax, byte [rel t_ptout + 8]
    ASSERT_EQ rax, 0x82             ; RSV1 cleared again
    movzx eax, byte [rel t_ptout + 9]
    ASSERT_EQ rax, 5
    movzx eax, byte [rel t_ptout + 10]
    ASSERT_EQ rax, 'H'
    EQ64 rel t_cnt_comp, 2

    ; redact callback: MODIFY, DROP, CLOSE; max_frame_bytes
    SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel mock_redact]
    xor edx, edx
    call reenc_policy_set_redact_cb
    lea rdi, [rel _s_xmsg]
    mov esi, 3
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, 1
    lea rdi, [rel _s_drop_msg]
    mov esi, 15
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, 1                ; consumed, nothing emitted
    lea rdi, [rel _s_close_msg]
    mov esi, 9
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_CLOSED
    mov edi, 2
    call drain_decode
    ASSERT_EQ rax, 2
    movzx eax, byte [rel t_ptout + 2]
    ASSERT_EQ rax, 'X'
    MEMEQ t_ptout + 5, _s_close1008, 4
    SETUP
    mov qword [rel t_bridge + reenc_bridge.policy + reenc_policy_cfg.max_frame_bytes], 10
    lea rdi, [rel _s_auth_msg]
    mov esi, 20
    mov edx, WS_OP_TEXT
    call relay_frame
    ASSERT_EQ rax, AEGIS_ERR_TOO_LARGE
    mov edi, 1
    call drain_decode
    MEMEQ t_ptout, _s_close1009, 4

    ; UTF-8 DFA across chunks and Close payload rules
    mov dword [rel t_sv], 0
    lea rdi, [rel t_sv]
    lea rsi, [rel v_utf8_msg + 1]
    mov edx, 1
    call reenc_ws_utf8_validate_step
    ASSERT_EQ rax, 0
    EQ32 rel t_sv, 24               ; one continuation byte outstanding
    lea rdi, [rel t_sv]
    lea rsi, [rel v_utf8_msg + 2]
    mov edx, 1
    call reenc_ws_utf8_validate_step
    EQ32 rel t_sv, 0
    lea rdi, [rel t_sv]
    lea rsi, [rel _utf8_bad]
    mov edx, 1
    call reenc_ws_utf8_validate_step
    ASSERT_EQ rax, AEGIS_ERR_UTF8
    lea rdi, [rel _s_bye]
    mov esi, 5
    call reenc_ws_validate_close
    ASSERT_EQ rax, 0
    lea rdi, [rel _s_badclose]
    mov esi, 2
    call reenc_ws_validate_close
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    lea rdi, [rel _s_bye]
    mov esi, 1
    call reenc_ws_validate_close
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

; ============================================================================
; 9. audit, auto-rekey, retired-key zeroization
; ============================================================================
test_audit:
    FN_PROLOGUE 0
    SETUP
    lea rdi, [rel t_bridge]
    xor esi, esi
    mov edx, 3
    mov ecx, 1
    call reenc_audit_configure
    ASSERT_EQ rax, 0
    lea rdi, [rel t_bridge]
    lea rsi, [rel mock_rekey_cb]
    xor edx, edx
    lea rcx, [rel mock_audit_cb]
    xor r8d, r8d
    call reenc_audit_set_callbacks
    xor r12d, r12d
.s:
    mov edi, 8
    mov esi, r12d
    call seal_pat
    inc r12d
    cmp r12d, 3
    jb .s
    EQ64 rel t_cnt_rekey, 1
    EQ64 rel t_bridge + reenc_bridge.audit + reenc_audit_cfg.pending_rekey_flags, REENC_REKEY_HIT_RECORDS
    EQ64 rel t_last_evt, REENC_AUDIT_EVT_AUTO_REKEY
    lea rdi, [rel t_bridge]
    call reenc_audit_check_auto_rekey
    ASSERT_EQ rax, REENC_REKEY_HIT_RECORDS
    EQ64 rel t_cnt_rekey, 1         ; latched: no second callback
    lea rdi, [rel t_bridge]
    mov esi, 2
    lea rdx, [rel v_key_c]
    lea rcx, [rel v_iv_c]
    call reenc_epoch_cipher_switch
    EQ64 rel t_last_evt, REENC_AUDIT_EVT_EPOCH_MIGRATE
    EQ64 rel t_bridge + reenc_bridge.audit + reenc_audit_cfg.pending_rekey_flags, 0
    ; byte threshold on a fresh bridge
    SETUP
    lea rdi, [rel t_bridge]
    mov esi, 20
    xor edx, edx
    mov ecx, 1
    call reenc_audit_configure
    lea rdi, [rel t_bridge]
    lea rsi, [rel mock_rekey_cb]
    xor edx, edx
    xor ecx, ecx
    xor r8d, r8d
    call reenc_audit_set_callbacks
    mov edi, 25
    xor esi, esi
    call seal_pat
    EQ64 rel t_cnt_rekey, 1
    lea rdi, [rel t_bridge]
    call reenc_audit_check_auto_rekey
    ASSERT_EQ rax, REENC_REKEY_HIT_BYTES
    ; retire / release / zeroize accounting
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_a]
    mov edx, 2
    call reenc_audit_retire_key
    ASSERT_GE rax, 0
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_audit_release_key_ref
    ASSERT_EQ rax, 0
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_audit_verify_zeroized
    ASSERT_EQ rax, 0                ; one reference left
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_audit_release_key_ref
    lea rdi, [rel t_bridge]
    xor esi, esi
    call reenc_audit_verify_zeroized
    ASSERT_EQ rax, 1
    EQ64 ST(keys_zeroized), 1
    lea rdi, [rel t_bridge]
    call reenc_audit_zeroize_retired
    ASSERT_EQ rax, 0
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_stats]
    call reenc_audit_get_stats
    EQ64 rel t_stats + reenc_stats.bytes_out_pt, 25
    lea rdi, [rel t_bridge]
    call reenc_audit_reset_stats
    EQ64 ST(bytes_out_pt), 0
    FN_EPILOGUE 0

; ============================================================================
; 10. Session A inbound paths: KeyUpdate, alerts, CCS, tamper, capacity
; ============================================================================
test_rx_paths:
    FN_PROLOGUE 0
    ; peer KeyUpdate -> pending flag -> rx key advanced from the new secret
    SETUP
    lea rdi, [rel _s_ku_notreq]
    mov esi, 5
    mov edx, TLS_CT_HANDSHAKE
    lea rcx, [rel t_km_a]
    xor r8d, r8d
    call rx_push_ex
    RELAY
    ASSERT_EQ rax, 0
    mov rax, [rel t_bridge + reenc_bridge.flags]
    and eax, REENC_FLAG_RX_REKEY_PENDING
    ASSERT_EQ rax, REENC_FLAG_RX_REKEY_PENDING
    lea rdi, [rel t_bridge]
    lea rsi, [rel v_secret]
    xor edx, edx
    call reenc_epoch_rx_key_update
    ASSERT_EQ rax, 0
    mov rax, [rel t_bridge + reenc_bridge.flags]
    and eax, REENC_FLAG_RX_REKEY_PENDING
    ASSERT_EQ rax, 0
    EQ32 rel t_bridge + reenc_bridge.rx_key + aegis_key_material.epoch, 1
    EQ64 rel t_bridge + reenc_bridge.rx_key + aegis_key_material.seq, 0
    MEMEQ t_bridge + reenc_bridge.rx_key + aegis_key_material.key, v_derived_key_chacha, 32
    lea rdi, [rel t_km_x]
    mov esi, 1
    xor edx, edx
    xor ecx, ecx
    call km_make
    lea rdi, [rel t_km_x + aegis_key_material.key]
    lea rsi, [rel v_derived_key_chacha]
    mov edx, 32
    call aegis_memcpy
    lea rdi, [rel t_km_x + aegis_key_material.iv]
    lea rsi, [rel v_derived_iv]
    mov edx, 12
    call aegis_memcpy
    lea rdi, [rel t_src]
    mov esi, 1
    mov edx, WS_OP_TEXT
    lea rcx, [rel _s_hello]
    mov r8d, 5
    mov r9d, 0x3D21FA37
    call ws_build
    lea rdi, [rel t_src]
    mov rsi, rax
    mov edx, 23
    lea rcx, [rel t_km_x]
    xor r8d, r8d
    call rx_push_ex
    RELAY
    ASSERT_EQ rax, 1

    ; close_notify is answered in kind and ends the relay
    SETUP
    lea rdi, [rel _s_alert_cn]
    mov esi, 2
    mov edx, TLS_CT_ALERT
    lea rcx, [rel t_km_a]
    xor r8d, r8d
    call rx_push_ex
    RELAY
    EQ32 BR(state), REENC_STATE_DRAINING
    mov edi, 1
    call drain_decode
    ASSERT_EQ rax, 1
    EQ64 rel t_ref_ct, TLS_CT_ALERT
    EQ32 rel t_lens, 2
    ; fatal alert, legacy CCS, tampered record
    SETUP
    lea rdi, [rel _s_alert_fat]
    mov esi, 2
    mov edx, TLS_CT_ALERT
    lea rcx, [rel t_km_a]
    xor r8d, r8d
    call rx_push_ex
    RELAY
    ASSERT_EQ rax, AEGIS_ERR_ALERT
    SETUP
    lea rdi, [rel _s_ccs]
    mov esi, 6
    call rx_raw
    RELAY
    ASSERT_EQ rax, 0
    EQ64 rel t_rxring + aegis_ring.count, 0
    SETUP
    lea rdi, [rel v_ws_hello_masked]
    mov esi, 11
    call rx_push
    mov rax, [rel t_rxring + aegis_ring.count]
    lea rcx, [rel t_rxbuf]
    xor byte [rcx + rax - 1], 1
    RELAY
    ASSERT_EQ rax, AEGIS_ERR_BAD_MAC
    EQ32 BR(state), REENC_STATE_ERROR
    EQ64 rel t_bridge + reenc_bridge.rx_key + aegis_key_material.seq, 0
    ; direct decrypt API: peek / capacity check leaves ring and sequence intact
    SETUP
    lea rdi, [rel _s_aegis]
    mov esi, 7
    call rx_push
    lea rdi, [rel t_bridge]
    call reenc_rx_peek_record
    ASSERT_EQ rax, 29
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_tmp1]
    mov edx, 3
    lea rcx, [rel t_sv]
    call reenc_rx_decrypt_record
    ASSERT_EQ rax, AEGIS_ERR_OVERFLOW
    EQ64 rel t_rxring + aegis_ring.count, 29
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_tmp1]
    mov edx, 64
    lea rcx, [rel t_sv]
    call reenc_rx_decrypt_record
    ASSERT_EQ rax, 7
    lea rdi, [rel t_bridge]
    call reenc_rx_peek_record
    ASSERT_EQ rax, AEGIS_ERR_AGAIN
    lea rdi, [rel t_work]           ; inbound ciphertext and plaintext staging scrubbed
    mov esi, (2 * REENC_WORK_REGION)
    call is_zero
    ASSERT_EQ rax, 1
    FN_EPILOGUE 0

; ============================================================================
; 11. ABI: rbx, rbp(rsp), r12-r15 survive every exported call
; ============================================================================
test_abi_registers:
    FN_PROLOGUE 0
    SETUP
    mov qword [rel t_abi_bad], 0
    mov [rel t_abi_rsp], rsp
    ABI_SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel _s_aegis]
    mov edx, 17
    mov ecx, 23
    xor r8d, r8d
    call reenc_tx_seal_record
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_out]
    mov edx, 100
    call reenc_tx_drain
    ABI_CHECK
    mov edi, 20
    xor esi, esi
    call seal_pat
    ABI_SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_km_c]
    call reenc_epoch_migrate
    ABI_CHECK
    ABI_SETUP
    RELAY
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel v_redact_in]
    mov esi, v_redact_in_len
    lea rdx, [rel t_tmp1]
    mov ecx, 4096
    xor r8d, r8d
    xor r9d, r9d
    call reenc_policy_redact_headers
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel t_tmp1]
    mov esi, 77
    mov edx, 0x01020304
    mov ecx, 3
    call reenc_ws_sse2_mask
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel v_ws_hello_masked]
    mov esi, 11
    mov edx, 1
    xor ecx, ecx
    lea r8, [rel t_meta]
    call reenc_ws_parse_hdr
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel t_bridge]
    lea rsi, [rel t_stats]
    call reenc_audit_get_stats
    ABI_CHECK
    ABI_SETUP
    lea rdi, [rel t_bridge]
    call reenc_audit_check_auto_rekey
    ABI_CHECK
    EQ64 rel t_abi_bad, 0
    mov rax, rsp
    ASSERT_EQ rax, [rel t_abi_rsp]
    ; destroy zeroizes key material, retired slots and the work buffer
    lea rdi, [rel t_bridge]
    call reenc_bridge_destroy
    lea rdi, [rel t_bridge + reenc_bridge.rx_key]
    mov esi, 256
    call is_zero
    ASSERT_EQ rax, 1
    lea rdi, [rel t_work]
    mov esi, 65536
    call is_zero
    ASSERT_EQ rax, 1
    FN_EPILOGUE 0

aegis_main:
    FN_PROLOGUE 0
    lea rax, [rel vta_seal]
    mov [rel t_vta + aegis_aead_vtable.seal], rax
    lea rax, [rel vta_open]
    mov [rel t_vta + aegis_aead_vtable.open], rax
    lea rax, [rel vtb_seal]
    mov [rel t_vtb + aegis_aead_vtable.seal], rax
    lea rax, [rel vtb_open]
    mov [rel t_vtb + aegis_aead_vtable.open], rax
    lea rax, [rel mock_hkdf]
    mov [rel t_hashvt + aegis_hash_vtable.hkdf_expand_label], rax

    TEST_SUITE_BEGIN "reencrypt"
    TEST_RUN "component_info_and_layout", test_info
    TEST_RUN "bridge_lifecycle_and_destroy", test_lifecycle
    TEST_RUN "tls13_nonce_hdr_inner_plaintext", test_tls_codecs
    TEST_RUN "ws_header_codec_cases", test_ws_codec
    TEST_RUN "sse2_mask_sweep_and_rfc6455", test_sse2_mask
    TEST_RUN "iov_gather_pipeline", test_iov
    TEST_RUN "seal_golden_drain_and_errors", test_seal_golden
    TEST_RUN "ring_wrap_backpressure_slots", test_ring_wrap
    TEST_RUN "migrate_partial_drain_fifo", test_migrate_partial
    TEST_RUN "migrate_keyupdate_pinned_prefix", test_migrate_pinned
    TEST_RUN "epoch_derivation_and_errors", test_epoch_derive
    TEST_RUN "relay_chacha_to_aes_golden", test_relay_golden
    TEST_RUN "relay_fragments_across_records", test_relay_fragments
    TEST_RUN "relay_large_frame_streaming", test_relay_big_split
    TEST_RUN "relay_iov_split_16k", test_relay_iov_split
    TEST_RUN "relay_coalesce_records", test_relay_coalesce
    TEST_RUN "relay_utf8_control_protocol", test_relay_utf8_ctrl
    TEST_RUN "relay_backpressure_resume", test_relay_resume
    TEST_RUN "policy_redact_compress_callbacks", test_policy
    TEST_RUN "audit_autorekey_zeroize", test_audit
    TEST_RUN "rx_keyupdate_alert_tamper", test_rx_paths
    TEST_RUN "abi_registers_and_hygiene", test_abi_registers
    TEST_SUITE_END
    FN_EPILOGUE 0
