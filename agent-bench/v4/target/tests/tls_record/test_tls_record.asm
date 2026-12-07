; ============================================================================
; tests/tls_record/test_tls_record.asm — Standalone Unit Tests for tls_record
; ============================================================================
; Pure x86-64 + SSE2 NASM test suite using core/test.inc and deterministic
; mock AEAD / HKDF / RNG callbacks (no dependencies on other modules).
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"
%include "test.inc"
%include "tls_record.inc"

DEFINE_OS_ENTRY aegis_main

; Core imports
extern aegis_memcpy
extern aegis_memset
extern aegis_memcmp
extern aegis_consttime_eq
extern aegis_ring_init
extern aegis_ring_reset

; tls_record imports
extern tls_record_component_info
extern tls_record_get_ctx_size
extern tls_record_cipher_is_valid
extern tls_record_cipher_key_len
extern tls_record_ct_name
extern tls_record_alert_name
extern tls_record_set_pad_policy

extern tls_record_hdr_parse
extern tls_record_hdr_write
extern tls_record_hdr_validate
extern tls_record_acc_init
extern tls_record_ring_pull_frame
extern tls_record_ring_push_frame
extern tls_record_wire_split_copy

extern tls_nonce_build
extern tls_nonce_build_sse2
extern tls_seq_init
extern tls_seq_get
extern tls_seq_remaining
extern tls_seq_check_available
extern tls_seq_advance
extern tls_seq_set_limit
extern tls_seq_set_soft_limit
extern tls_seq_needs_rekey

extern tls_inner_build
extern tls_inner_parse
extern tls_inner_parse_scalar

extern tls_record_ctx_init
extern tls_record_ctx_destroy
extern tls_record_install_key
extern tls_record_set_traffic_secret
extern tls_record_rotate_key
extern tls_record_get_epoch
extern tls_record_get_key_phase
extern tls_record_get_seq
extern tls_record_set_seq_limit
extern tls_record_seal
extern tls_record_seal_padded
extern tls_record_open
extern tls_record_open_ring
extern tls_record_seal_ring
extern tls_record_build_key_update
extern tls_record_parse_key_update

extern tls_alert_is_fatal
extern tls_alert_for_error
extern tls_alert_build_plaintext_record
extern tls_alert_seal
extern tls_alert_seal_for_error
extern tls_record_skip_ccs_ring
extern tls_record_get_stats

section .rodata
_exp_mod_name:      db "tls_record", 0

; Static 12-byte IV for RFC 8446 §5.3 nonce tests
_test_iv12:
    db 0x10, 0x20, 0x30, 0x40
    db 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x11, 0x22

; Expected nonces for seq = 0, 1, 256, 0x01020304:
; nonce[0..3] = 10 20 30 40
; seq = 0          -> 00 00 00 00 00 00 00 00 -> aa bb cc dd ee ff 11 22
_exp_nonce_0:
    db 0x10, 0x20, 0x30, 0x40, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x11, 0x22
; seq = 1          -> 00 00 00 00 00 00 00 01 -> aa bb cc dd ee ff 11 23
_exp_nonce_1:
    db 0x10, 0x20, 0x30, 0x40, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x11, 0x23
; seq = 256 (0x100)-> 00 00 00 00 00 00 01 00 -> aa bb cc dd ee ff 10 22
_exp_nonce_256:
    db 0x10, 0x20, 0x30, 0x40, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x10, 0x22
; seq = 0x01020304 -> 00 00 00 00 01 02 03 04 -> aa bb cc dd ef fd 12 26
_exp_nonce_1020304:
    db 0x10, 0x20, 0x30, 0x40, 0xaa, 0xbb, 0xcc, 0xdd, 0xef, 0xfd, 0x12, 0x26

; 32-byte traffic secret & test keys
_test_secret32:
    db 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08
    db 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10
    db 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18
    db 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20

_test_secret32_next:
    db 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8
    db 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0
    db 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8
    db 0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc0

_sample_msg:
    db "AegisWS TLS 1.3 record payload!", 0

; Payload ending in multiple 0x00 bytes
_trailing_zero_payload:
    db 0x41, 0x42, 0x43, 0x00, 0x00, 0x00

; Middlebox CCS record: 14 03 03 00 01 01
_ccs_record:
    db 0x14, 0x03, 0x03, 0x00, 0x01, 0x01

section .bss
    alignb 16
_mock_aead_vtbl:    resb AEGIS_AEAD_VTABLE_SIZE
    alignb 16
_mock_hash_vtbl:    resb AEGIS_HASH_VTABLE_SIZE
    alignb 16
_mock_env_cbs:      resb AEGIS_ENV_CBS_SIZE
    alignb 16
_ctx_tx:        resb TLS_RECORD_CTX_SIZE
    alignb 16
_ctx_rx:        resb TLS_RECORD_CTX_SIZE
    alignb 16
_ring_buf:      resb 65536
    alignb 16
_ring:          resb AEGIS_RING_SIZE
    alignb 16
_acc:           resb TLS_STREAM_ACC_SIZE
    alignb 16
_wire_buf:      resb 32768
    alignb 16
_plain_buf:     resb 32768
    alignb 16
_km_tmp:        resb AEGIS_KEY_MATERIAL_SIZE
    alignb 16
_hdr_tmp:       resb TLS_RECORD_HDR_SIZE
    alignb 16
_meta_tmp:      resb TLS_RECORD_META_SIZE
    alignb 16
_stats_tmp:     resb TLS_RECORD_STATS_SIZE
    alignb 16
_nonce_out:     resb 16
    alignb 16
_rng_counter:   resq 1

section .text

; ============================================================================
; Deterministic Mock Callbacks (SysV AMD64)
; ============================================================================

; ----------------------------------------------------------------------------
; _mock_compute_tag(rdi=km, rsi=nonce12, rdx=aad, rcx=aad_len,
;                   r8=ct, r9=ct_len, [rsp+8]=tag16_out)
; Deterministic keyed MAC over key, nonce12, aad, and ciphertext.
; ----------------------------------------------------------------------------
_mock_compute_tag:
    FN_PROLOGUE 16
    ; arg7 is at [rbp + 24 + 48 + 8] = [rbp + 80]
    mov r12, rdi            ; km
    mov r13, rsi            ; nonce12
    mov r14, rdx            ; aad
    mov r15, rcx            ; aad_len
    mov rbx, [rbp + 80]     ; tag16_out
    mov [rbp + 0], r8       ; ct
    mov [rbp + 8], r9       ; ct_len

    ; Seed tag16 from km.key[0..15] XOR nonce12[0..11]
    xor ecx, ecx
.seed_loop:
    cmp ecx, 16
    jae .mix_aad
    mov al, [r12 + aegis_key_material.key + rcx]
    cmp ecx, 12
    jae .no_nonce
    xor al, [r13 + rcx]
.no_nonce:
    xor al, cl
    mov [rbx + rcx], al
    inc ecx
    jmp .seed_loop

.mix_aad:
    xor rcx, rcx
.aad_loop:
    cmp rcx, r15
    jae .mix_ct
    mov al, [r14 + rcx]
    mov rdx, rcx
    and rdx, 15
    xor [rbx + rdx], al
    add byte [rbx + rdx], 0x3d
    inc rcx
    jmp .aad_loop

.mix_ct:
    mov r8, [rbp + 0]       ; ct
    mov r9, [rbp + 8]       ; ct_len
    xor rcx, rcx
.ct_loop:
    cmp rcx, r9
    jae .done
    mov al, [r8 + rcx]
    mov rdx, rcx
    and rdx, 15
    add al, cl
    xor [rbx + rdx], al
    rol byte [rbx + rdx], 1
    inc rcx
    jmp .ct_loop

.done:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mock_aead_seal(rdi=km, rsi=nonce12, rdx=aad, rcx=aad_len, r8=pt, r9=pt_len,
;                [rsp+8]=ct_out, [rsp+16]=tag16_out) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
mock_aead_seal:
    FN_PROLOGUE 16
    ; arg7 (ct_out) = [rbp + 80], arg8 (tag16_out) = [rbp + 88]
    mov r12, rdi            ; km
    mov r13, rsi            ; nonce12
    mov r14, r8             ; pt
    mov r15, r9             ; pt_len
    mov rbx, [rbp + 80]     ; ct_out
    mov [rbp + 0], rdx      ; aad
    mov [rbp + 8], rcx      ; aad_len

    ; Encrypt: ct[i] = pt[i] ^ key[i & 15] ^ nonce[i % 12] ^ (i & 0xff)
    xor rcx, rcx
.enc_loop:
    cmp rcx, r15
    jae .make_tag
    mov rax, rcx
    xor edx, edx
    mov r8d, 12
    div r8                  ; rdx = i % 12
    mov r9, rcx
    and r9, 15
    mov al, [r12 + aegis_key_material.key + r9]
    xor al, [r13 + rdx]
    xor al, cl
    xor al, [r14 + rcx]
    mov [rbx + rcx], al
    inc rcx
    jmp .enc_loop

.make_tag:
    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp + 0]      ; aad
    mov rcx, [rbp + 8]      ; aad_len
    mov r8, rbx             ; ct_out
    mov r9, r15             ; ct_len
    sub rsp, 8
    push qword [rbp + 88]   ; tag16_out
    call _mock_compute_tag
    add rsp, 16

    xor eax, eax
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mock_aead_open(rdi=km, rsi=nonce12, rdx=aad, rcx=aad_len, r8=ct, r9=ct_len,
;                [rsp+8]=tag16, [rsp+16]=pt_out) -> rax = AEGIS_OK or BAD_MAC
; ----------------------------------------------------------------------------
mock_aead_open:
    FN_PROLOGUE 32
    ; arg7 (tag16) = [rbp + 40 + 48 + 8] = [rbp + 96]
    ; arg8 (pt_out) = [rbp + 104]
    mov r12, rdi            ; km
    mov r13, rsi            ; nonce12
    mov r14, r8             ; ct
    mov r15, r9             ; ct_len
    mov rbx, [rbp + 104]    ; pt_out

    ; Recompute expected tag into [rbp + 0..15]
    sub rsp, 8
    lea rax, [rbp + 0]
    push rax
    call _mock_compute_tag
    add rsp, 16

    ; Constant-time tag comparison
    lea rdi, [rbp + 0]
    mov rsi, [rbp + 96]
    mov rdx, 16
    call aegis_consttime_eq
    test eax, eax
    jz .bad_mac

    ; Decrypt
    xor rcx, rcx
.dec_loop:
    cmp rcx, r15
    jae .ok
    mov rax, rcx
    xor edx, edx
    mov r8d, 12
    div r8
    mov r9, rcx
    and r9, 15
    mov al, [r12 + aegis_key_material.key + r9]
    xor al, [r13 + rdx]
    xor al, cl
    xor al, [r14 + rcx]
    mov [rbx + rcx], al
    inc rcx
    jmp .dec_loop

.ok:
    xor eax, eax
    FN_EPILOGUE 32
.bad_mac:
    mov rax, AEGIS_ERR_BAD_MAC
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; mock_hkdf_expand_label(rdi=secret, rsi=lbl, rdx=llen, rcx=ctx, r8=clen,
;                        r9=out, [rsp+8]=olen) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
mock_hkdf_expand_label:
    FN_PROLOGUE 0
    ; arg7 (olen) = [rbp + 8 + 48 + 8] = [rbp + 64]
    mov r12, rdi            ; secret
    mov r13, rsi            ; lbl
    mov r14, rdx            ; llen
    mov r15, r9             ; out
    mov rbx, [rbp + 64]     ; olen

    xor rcx, rcx
.loop:
    cmp rcx, rbx
    jae .ok
    mov rax, rcx
    and rax, 31
    mov al, [r12 + rax]
    xor al, cl
    test r14, r14
    jz .store
    push rcx
    mov rax, rcx
    xor edx, edx
    div r14                 ; rdx = i % llen
    pop rcx
    ; reload secret byte + xor lbl[i % llen]
    mov r8, rcx
    and r8, 31
    mov al, [r12 + r8]
    xor al, cl
    xor al, [r13 + rdx]
    add al, 0x5a
.store:
    mov [r15 + rcx], al
    inc rcx
    jmp .loop
.ok:
    xor eax, eax
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mock_rng_fill(rdi=ctx, rsi=out_ptr, rdx=len) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
mock_rng_fill:
    xor rcx, rcx
.loop:
    cmp rcx, rdx
    jae .done
    mov rax, [rel _rng_counter]
    inc qword [rel _rng_counter]
    xor al, 0x57
    mov [rsi + rcx], al
    inc rcx
    jmp .loop
.done:
    xor eax, eax
    ret

; ============================================================================
; Test Cases
; ============================================================================

; ----------------------------------------------------------------------------
; test_component_info
; ----------------------------------------------------------------------------
test_component_info:
    FN_PROLOGUE 0
    call tls_record_component_info
    ASSERT_NE rax, 0
    mov r12, rax

    mov rdi, [r12 + aegis_component_info.name_ptr]
    lea rsi, [rel _exp_mod_name]
    mov rdx, 11
    call aegis_memcmp
    ASSERT_EQ rax, 0

    call tls_record_get_ctx_size
    ASSERT_EQ rax, TLS_RECORD_CTX_SIZE

    mov edi, AEGIS_CIPHER_CHACHA20_POLY1305
    call tls_record_cipher_is_valid
    ASSERT_EQ rax, 1

    mov edi, AEGIS_CIPHER_AES_128_GCM
    call tls_record_cipher_key_len
    ASSERT_EQ rax, 16

    mov edi, 99
    call tls_record_cipher_is_valid
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; test_wire_hdr_and_overflow
; ----------------------------------------------------------------------------
test_wire_hdr_and_overflow:
    FN_PROLOGUE 16
    ; Write valid ApplicationData header of max ciphertext length (16640)
    mov edi, TLS_CT_APPLICATION_DATA
    mov esi, TLS_VER_TLS12
    mov edx, TLS_REC_MAX_CIPHERTEXT
    lea rcx, [rbp + 0]
    call tls_record_hdr_write
    ASSERT_EQ rax, 5

    ; Parse it back
    lea rdi, [rbp + 0]
    mov rsi, 5
    lea rdx, [rel _hdr_tmp]
    call tls_record_hdr_parse
    ASSERT_EQ rax, 5
    movzx eax, byte [rel _hdr_tmp + tls_record_hdr.content_type]
    ASSERT_EQ rax, TLS_CT_APPLICATION_DATA
    movzx eax, word [rel _hdr_tmp + tls_record_hdr.length]
    ASSERT_EQ rax, TLS_REC_MAX_CIPHERTEXT

    ; Reject ciphertext overflow (16641) on write and parse
    mov edi, TLS_CT_APPLICATION_DATA
    mov esi, TLS_VER_TLS12
    mov edx, 16641
    lea rcx, [rbp + 0]
    call tls_record_hdr_write
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW

    ; Craft raw 16641 (0x4101) header -> tls_record_hdr_parse must return OVERFLOW
    mov byte [rbp + 0], TLS_CT_APPLICATION_DATA
    mov byte [rbp + 1], 0x03
    mov byte [rbp + 2], 0x03
    mov byte [rbp + 3], 0x41
    mov byte [rbp + 4], 0x01
    lea rdi, [rbp + 0]
    mov rsi, 5
    lea rdx, [rel _hdr_tmp]
    call tls_record_hdr_parse
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW

    ; Reject plaintext Handshake > 16384 (16385) on write and validate
    mov edi, TLS_CT_HANDSHAKE
    mov esi, TLS_VER_TLS12
    mov edx, 16385
    lea rcx, [rbp + 0]
    call tls_record_hdr_write
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW

    mov byte [rbp + 0], TLS_CT_HANDSHAKE
    mov byte [rbp + 1], 0x03
    mov byte [rbp + 2], 0x03
    mov byte [rbp + 3], 0x40
    mov byte [rbp + 4], 0x01
    lea rdi, [rbp + 0]
    mov rsi, 5
    lea rdx, [rel _hdr_tmp]
    call tls_record_hdr_parse
    ASSERT_EQ rax, 5
    lea rdi, [rel _hdr_tmp]
    xor esi, esi            ; epoch 0 plaintext
    mov edx, 1
    call tls_record_hdr_validate
    ASSERT_EQ rax, AEGIS_ERR_RECORD_OVERFLOW

    ; Partial header (< 5 bytes) -> AEGIS_ERR_AGAIN
    lea rdi, [rbp + 0]
    mov rsi, 4
    lea rdx, [rel _hdr_tmp]
    call tls_record_hdr_parse
    ASSERT_EQ rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; test_split_record_streaming
; ----------------------------------------------------------------------------
test_split_record_streaming:
    FN_PROLOGUE 0
    lea rdi, [rel _ring]
    lea rsi, [rel _ring_buf]
    mov rdx, 65536
    xor ecx, ecx
    call aegis_ring_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _acc]
    call tls_record_acc_init
    ASSERT_EQ rax, AEGIS_OK

    ; Build a 37-byte record (5B hdr + 32B payload) in _wire_buf
    mov edi, TLS_CT_HANDSHAKE
    mov esi, TLS_VER_TLS12
    mov edx, 32
    lea rcx, [rel _wire_buf]
    call tls_record_hdr_write
    ASSERT_EQ rax, 5

    lea rdi, [rel _wire_buf + 5]
    lea rsi, [rel _sample_msg]
    mov rdx, 32
    call aegis_memcpy

    ; Feed 3 bytes (partial header)
    lea rdi, [rel _wire_buf]
    mov rsi, 3
    mov rdx, 3
    lea rcx, [rel _ring]
    call tls_record_wire_split_copy
    ASSERT_EQ rax, 3

    lea rdi, [rel _acc]
    lea rsi, [rel _ring]
    lea rdx, [rel _plain_buf]
    mov rcx, 32768
    lea r8, [rel _hdr_tmp]
    call tls_record_ring_pull_frame
    ASSERT_EQ rax, AEGIS_ERR_AGAIN

    ; Feed next 11 bytes in 2-byte chunks (header complete, body partial)
    lea rdi, [rel _wire_buf + 3]
    mov rsi, 11
    mov rdx, 2
    lea rcx, [rel _ring]
    call tls_record_wire_split_copy
    ASSERT_EQ rax, 11

    lea rdi, [rel _acc]
    lea rsi, [rel _ring]
    lea rdx, [rel _plain_buf]
    mov rcx, 32768
    lea r8, [rel _hdr_tmp]
    call tls_record_ring_pull_frame
    ASSERT_EQ rax, AEGIS_ERR_AGAIN

    ; Feed remaining 23 bytes in 5-byte chunks
    lea rdi, [rel _wire_buf + 14]
    mov rsi, 23
    mov rdx, 5
    lea rcx, [rel _ring]
    call tls_record_wire_split_copy
    ASSERT_EQ rax, 23

    lea rdi, [rel _acc]
    lea rsi, [rel _ring]
    lea rdx, [rel _plain_buf]
    mov rcx, 32768
    lea r8, [rel _hdr_tmp]
    call tls_record_ring_pull_frame
    ASSERT_EQ rax, 37

    lea r8, [rel _plain_buf]
    lea r9, [rel _wire_buf]
    ASSERT_MEM_EQ r8, r9, 37
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; test_nonce_be_seq_vectors
; ----------------------------------------------------------------------------
test_nonce_be_seq_vectors:
    FN_PROLOGUE 0
    ; seq = 0
    lea rdi, [rel _test_iv12]
    xor esi, esi
    lea rdx, [rel _nonce_out]
    call tls_nonce_build
    ASSERT_EQ rax, AEGIS_OK
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_0]
    ASSERT_MEM_EQ r8, r9, 12

    lea rdi, [rel _test_iv12]
    xor esi, esi
    lea rdx, [rel _nonce_out]
    call tls_nonce_build_sse2
    ASSERT_EQ rax, AEGIS_OK
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_0]
    ASSERT_MEM_EQ r8, r9, 12

    ; seq = 1
    lea rdi, [rel _test_iv12]
    mov rsi, 1
    lea rdx, [rel _nonce_out]
    call tls_nonce_build
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_1]
    ASSERT_MEM_EQ r8, r9, 12

    lea rdi, [rel _test_iv12]
    mov rsi, 1
    lea rdx, [rel _nonce_out]
    call tls_nonce_build_sse2
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_1]
    ASSERT_MEM_EQ r8, r9, 12

    ; seq = 256
    lea rdi, [rel _test_iv12]
    mov rsi, 256
    lea rdx, [rel _nonce_out]
    call tls_nonce_build
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_256]
    ASSERT_MEM_EQ r8, r9, 12

    lea rdi, [rel _test_iv12]
    mov rsi, 256
    lea rdx, [rel _nonce_out]
    call tls_nonce_build_sse2
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_256]
    ASSERT_MEM_EQ r8, r9, 12

    ; seq = 0x01020304
    lea rdi, [rel _test_iv12]
    mov rsi, 0x01020304
    lea rdx, [rel _nonce_out]
    call tls_nonce_build
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_1020304]
    ASSERT_MEM_EQ r8, r9, 12

    lea rdi, [rel _test_iv12]
    mov rsi, 0x01020304
    lea rdx, [rel _nonce_out]
    call tls_nonce_build_sse2
    lea r8, [rel _nonce_out]
    lea r9, [rel _exp_nonce_1020304]
    ASSERT_MEM_EQ r8, r9, 12
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; test_seq_exhaustion
; ----------------------------------------------------------------------------
test_seq_exhaustion:
    FN_PROLOGUE 0
    lea rdi, [rel _km_tmp]
    xor esi, esi
    mov rdx, 3              ; hard limit = 3 (allows seq 0, 1, 2)
    call tls_seq_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _km_tmp]
    call tls_seq_remaining
    ASSERT_EQ rax, 3

    ; Advance 0 -> 1 -> 2 -> 3
    lea rdi, [rel _km_tmp]
    call tls_seq_advance
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _km_tmp]
    call tls_seq_advance
    ASSERT_EQ rax, AEGIS_OK
    lea rdi, [rel _km_tmp]
    call tls_seq_advance
    ASSERT_EQ rax, AEGIS_OK

    ; Now at limit 3 -> check_available and advance must fail with SEQ_LIMIT
    lea rdi, [rel _km_tmp]
    call tls_seq_check_available
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT

    lea rdi, [rel _km_tmp]
    call tls_seq_advance
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT

    ; 0xffffffffffffffff guard
    lea rdi, [rel _km_tmp]
    mov rsi, -1
    xor edx, edx
    call tls_seq_init
    lea rdi, [rel _km_tmp]
    call tls_seq_check_available
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; test_inner_plaintext_edge_cases
; ----------------------------------------------------------------------------
test_inner_plaintext_edge_cases:
    FN_PROLOGUE 32
    ; (a) Payload ending in 0x00 bytes + 29 bytes of zero padding (exercises SSE2 + scalar)
    lea rdi, [rel _trailing_zero_payload]
    mov rsi, 6
    mov edx, TLS_CT_APPLICATION_DATA
    mov rcx, 29
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_inner_build
    ASSERT_EQ rax, 36       ; 6 + 1 + 29

    ; Parse with SSE2 path
    lea rdi, [rel _wire_buf]
    mov rsi, 36
    lea rdx, [rbp + 0]      ; out_clen
    lea rcx, [rbp + 16]     ; out_ct
    lea r8, [rbp + 8]       ; out_pad
    call tls_inner_parse
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rbp + 0]
    ASSERT_EQ rax, 6
    movzx eax, byte [rbp + 16]
    ASSERT_EQ rax, TLS_CT_APPLICATION_DATA
    mov rax, [rbp + 8]
    ASSERT_EQ rax, 29
    lea r8, [rel _wire_buf]
    lea r9, [rel _trailing_zero_payload]
    ASSERT_MEM_EQ r8, r9, 6

    ; Parse with scalar path and verify identical result
    lea rdi, [rel _wire_buf]
    mov rsi, 36
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse_scalar
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rbp + 0]
    ASSERT_EQ rax, 6
    mov rax, [rbp + 8]
    ASSERT_EQ rax, 29

    ; (b) Zero-length ApplicationData with 0 padding (single byte 0x17)
    xor edi, edi
    xor esi, esi
    mov edx, TLS_CT_APPLICATION_DATA
    xor ecx, ecx
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_inner_build
    ASSERT_EQ rax, 1

    lea rdi, [rel _wire_buf]
    mov rsi, 1
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rbp + 0]
    ASSERT_EQ rax, 0
    movzx eax, byte [rbp + 16]
    ASSERT_EQ rax, TLS_CT_APPLICATION_DATA

    ; (c) All-zero decrypted buffers (1 byte, 16 bytes, 37 bytes) -> AEGIS_ERR_PROTOCOL
    lea rdi, [rel _wire_buf]
    xor esi, esi
    mov rdx, 64
    call aegis_memset

    lea rdi, [rel _wire_buf]
    mov rsi, 1
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_buf]
    mov rsi, 16
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_buf]
    mov rsi, 37
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _wire_buf]
    mov rsi, 37
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 16]
    lea r8, [rbp + 8]
    call tls_inner_parse_scalar
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; test_seal_open_and_tamper
; ----------------------------------------------------------------------------
test_seal_open_and_tamper:
    FN_PROLOGUE 0
    ; Init TX and RX contexts with mock AEAD + HKDF + env_cbs
    lea rdi, [rel _ctx_tx]
    lea rsi, [rel _mock_aead_vtbl]
    lea rdx, [rel _mock_hash_vtbl]
    lea rcx, [rel _mock_env_cbs]
    mov r8, TLS_CTX_F_ALLOW_CCS
    call tls_record_ctx_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _mock_aead_vtbl]
    lea rdx, [rel _mock_hash_vtbl]
    lea rcx, [rel _mock_env_cbs]
    mov r8, TLS_CTX_F_ALLOW_CCS
    call tls_record_ctx_init
    ASSERT_EQ rax, AEGIS_OK

    ; Install matching traffic secrets for epoch 2 (ApplicationData)
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    mov edx, AEGIS_CIPHER_CHACHA20_POLY1305
    mov ecx, TLS_EPOCH_APPLICATION
    lea r8, [rel _test_secret32]
    call tls_record_set_traffic_secret
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_rx]
    mov esi, TLS_DIR_RX
    mov edx, AEGIS_CIPHER_CHACHA20_POLY1305
    mov ecx, TLS_EPOCH_APPLICATION
    lea r8, [rel _test_secret32]
    call tls_record_set_traffic_secret
    ASSERT_EQ rax, AEGIS_OK

    ; Configure block-aligned padding (16-byte blocks) on TX
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_PAD_BLOCK_ALIGN
    mov edx, 16
    call tls_record_set_pad_policy
    ASSERT_EQ rax, AEGIS_OK

    ; Seal 31-byte message -> 31 + 1 = 32 -> 0 pad -> +16 tag + 5 hdr = 53 bytes
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _sample_msg]
    mov rcx, 31
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_record_seal
    ASSERT_EQ rax, 53
    mov r12, rax

    ; Open on RX
    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _wire_buf]
    mov rdx, r12
    lea rcx, [rel _plain_buf]
    mov r8, 32768
    lea r9, [rel _meta_tmp]
    call tls_record_open
    ASSERT_EQ rax, 31
    lea r8, [rel _plain_buf]
    lea r9, [rel _sample_msg]
    ASSERT_MEM_EQ r8, r9, 31
    movzx eax, byte [rel _meta_tmp + tls_record_meta.content_type]
    ASSERT_EQ rax, TLS_CT_APPLICATION_DATA
    mov rax, [rel _meta_tmp + tls_record_meta.seq]
    ASSERT_EQ rax, 0

    ; Seal a second record (seq = 1), tamper 1 bit in tag, verify BAD_MAC
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _sample_msg]
    mov rcx, 31
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_record_seal
    ASSERT_EQ rax, 53
    mov r12, rax

    xor byte [rel _wire_buf + 52], 0x01
    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _wire_buf]
    mov rdx, r12
    lea rcx, [rel _plain_buf]
    mov r8, 32768
    lea r9, [rel _meta_tmp]
    call tls_record_open
    ASSERT_EQ rax, AEGIS_ERR_BAD_MAC
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; test_key_rotation_and_seq_limit
; ----------------------------------------------------------------------------
test_key_rotation_and_seq_limit:
    FN_PROLOGUE 16
    ; Use _ctx_tx / _ctx_rx from previous test; check seqs (tx=2, rx=1)
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    call tls_record_get_seq
    ASSERT_EQ rax, 2

    ; Test KeyUpdate message build/parse
    mov edi, TLS_KEY_UPDATE_REQUESTED
    lea rsi, [rbp + 0]
    mov rdx, 16
    call tls_record_build_key_update
    ASSERT_EQ rax, 5

    lea rdi, [rbp + 0]
    mov rsi, 5
    lea rdx, [rbp + 8]
    call tls_record_parse_key_update
    ASSERT_EQ rax, AEGIS_OK
    movzx eax, byte [rbp + 8]
    ASSERT_EQ rax, TLS_KEY_UPDATE_REQUESTED

    ; Rotate TX & RX keys via HKDF "traffic upd" (new_secret = NULL)
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    xor edx, edx
    xor ecx, ecx
    call tls_record_rotate_key
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_rx]
    mov esi, TLS_DIR_RX
    xor edx, edx
    xor ecx, ecx
    call tls_record_rotate_key
    ASSERT_EQ rax, AEGIS_OK

    ; Verify epoch incremented to 3, key_phase toggled to 1, seq reset to 0
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    call tls_record_get_epoch
    ASSERT_EQ rax, 3

    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    call tls_record_get_key_phase
    ASSERT_EQ rax, 1

    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    call tls_record_get_seq
    ASSERT_EQ rax, 0

    ; Seal & open under rotated epoch 3 keys
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _trailing_zero_payload]
    mov rcx, 6
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_record_seal
    ASSERT_GE rax, 23
    mov r12, rax

    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _wire_buf]
    mov rdx, r12
    lea rcx, [rel _plain_buf]
    mov r8, 32768
    lea r9, [rel _meta_tmp]
    call tls_record_open
    ASSERT_EQ rax, 6
    lea r8, [rel _plain_buf]
    lea r9, [rel _trailing_zero_payload]
    ASSERT_MEM_EQ r8, r9, 6

    ; Enforce seq_limit = 2 on TX (currently at seq=1 -> 1 more allowed, then SEQ_LIMIT)
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    mov rdx, 2
    call tls_record_set_seq_limit
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _sample_msg]
    mov rcx, 10
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_record_seal
    ASSERT_GE rax, 27

    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _sample_msg]
    mov rcx, 10
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_record_seal
    ASSERT_EQ rax, AEGIS_ERR_SEQ_LIMIT
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; test_alerts_and_ccs_skip
; ----------------------------------------------------------------------------
test_alerts_and_ccs_skip:
    FN_PROLOGUE 16
    ; Plaintext alert builder
    mov edi, TLS_ALERT_LEVEL_FATAL
    mov esi, TLS_ALERT_RECORD_OVERFLOW
    lea rdx, [rel _wire_buf]
    mov rcx, 32768
    call tls_alert_build_plaintext_record
    ASSERT_EQ rax, 7

    ; TLS 1.3 fatality rule: warning + decode_error is still fatal
    mov edi, TLS_ALERT_LEVEL_WARNING
    mov esi, TLS_ALERT_DECODE_ERROR
    call tls_alert_is_fatal
    ASSERT_EQ rax, 1

    mov edi, TLS_ALERT_LEVEL_WARNING
    mov esi, TLS_ALERT_CLOSE_NOTIFY
    call tls_alert_is_fatal
    ASSERT_EQ rax, 0

    ; Ring streaming with leading middlebox CCS + encrypted record
    lea rdi, [rel _ring]
    lea rsi, [rel _ring_buf]
    mov rdx, 65536
    xor ecx, ecx
    call aegis_ring_init

    ; Push CCS record into ring
    lea rdi, [rel _ccs_record]
    mov rsi, 6
    mov rdx, 6
    lea rcx, [rel _ring]
    call tls_record_wire_split_copy
    ASSERT_EQ rax, 6

    ; Seal a fresh record from _ctx_tx (rotate first so seq_limit is reset? No, install fresh key)
    lea rdi, [rel _ctx_tx]
    mov esi, TLS_DIR_TX
    mov edx, AEGIS_CIPHER_AES_128_GCM
    mov ecx, 4
    lea r8, [rel _test_secret32_next]
    call tls_record_set_traffic_secret
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_rx]
    mov esi, TLS_DIR_RX
    mov edx, AEGIS_CIPHER_AES_128_GCM
    mov ecx, 4
    lea r8, [rel _test_secret32_next]
    call tls_record_set_traffic_secret
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _ctx_tx]
    mov esi, TLS_CT_APPLICATION_DATA
    lea rdx, [rel _sample_msg]
    mov rcx, 15
    lea r8, [rel _ring]
    call tls_record_seal_ring
    ASSERT_GE rax, 32

    ; tls_record_open_ring must transparently skip CCS and decrypt the AppData record
    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _ring]
    lea rdx, [rel _plain_buf]
    mov rcx, 32768
    lea r8, [rel _meta_tmp]
    call tls_record_open_ring
    ASSERT_EQ rax, 15
    lea r8, [rel _plain_buf]
    lea r9, [rel _sample_msg]
    ASSERT_MEM_EQ r8, r9, 15

    lea rdi, [rel _ctx_rx]
    lea rsi, [rel _stats_tmp]
    call tls_record_get_stats
    mov rax, [rel _stats_tmp + tls_record_stats.ccs_skipped]
    ASSERT_GE rax, 1

    ; Cleanup secrets
    lea rdi, [rel _ctx_tx]
    call tls_record_ctx_destroy
    lea rdi, [rel _ctx_rx]
    call tls_record_ctx_destroy
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; test_abi_callee_saved_registers
; ----------------------------------------------------------------------------
test_abi_callee_saved_registers:
    FN_PROLOGUE 16
    ; Load known sentinel values into all callee-saved GPRs (except rbp/rsp)
    mov rbx, 0x1111222233334444
    mov r12, 0x2222333344445555
    mov r13, 0x3333444455556666
    mov r14, 0x4444555566667777
    mov r15, 0x5555666677778888

    ; Call tls_nonce_build_sse2
    lea rdi, [rel _test_iv12]
    mov rsi, 0x01020304
    lea rdx, [rel _nonce_out]
    call tls_nonce_build_sse2

    ; Call tls_inner_build & tls_inner_parse
    lea rdi, [rel _trailing_zero_payload]
    mov rsi, 6
    mov edx, TLS_CT_APPLICATION_DATA
    mov rcx, 20
    lea r8, [rel _wire_buf]
    mov r9, 32768
    call tls_inner_build

    lea rdi, [rel _wire_buf]
    mov rsi, 27
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 8]
    lea r8, [rbp + 16 - 8]  ; wait: rbp+8..15 is 8B, use rbp+8 for ct and rbp+0 for clen
    lea r8, [rbp + 8]
    xor ecx, ecx
    call tls_inner_parse

    ; Verify all callee-saved registers are intact
    mov rax, 0x1111222233334444
    ASSERT_EQ rbx, rax
    mov rax, 0x2222333344445555
    ASSERT_EQ r12, rax
    mov rax, 0x3333444455556666
    ASSERT_EQ r13, rax
    mov rax, 0x4444555566667777
    ASSERT_EQ r14, rax
    mov rax, 0x5555666677778888
    ASSERT_EQ r15, rax
    FN_EPILOGUE 16

; ============================================================================
; Test Suite Entry Point
; ============================================================================
aegis_main:
    FN_PROLOGUE 0
    ; Initialize mock vtables using RIP-relative addresses
    lea rax, [rel mock_aead_seal]
    mov [rel _mock_aead_vtbl + aegis_aead_vtable.seal], rax
    lea rax, [rel mock_aead_open]
    mov [rel _mock_aead_vtbl + aegis_aead_vtable.open], rax
    lea rax, [rel mock_hkdf_expand_label]
    mov [rel _mock_hash_vtbl + aegis_hash_vtable.hkdf_expand_label], rax
    lea rax, [rel mock_rng_fill]
    mov [rel _mock_env_cbs + aegis_env_cbs.rng_fill], rax

    TEST_SUITE_BEGIN "tls_record"

    TEST_RUN "component_info_and_cipher_helpers", test_component_info
    TEST_RUN "wire_hdr_and_rfc8446_overflow_limits", test_wire_hdr_and_overflow
    TEST_RUN "split_record_ring_streaming", test_split_record_streaming
    TEST_RUN "nonce_be_seq_vectors_scalar_and_sse2", test_nonce_be_seq_vectors
    TEST_RUN "seq_limit_and_exhaustion", test_seq_exhaustion
    TEST_RUN "inner_plaintext_trailing_zero_and_allzero", test_inner_plaintext_edge_cases
    TEST_RUN "seal_open_padding_and_tamper_bad_mac", test_seal_open_and_tamper
    TEST_RUN "key_rotation_key_update_and_seq_limit", test_key_rotation_and_seq_limit
    TEST_RUN "alerts_and_middlebox_ccs_skip", test_alerts_and_ccs_skip
    TEST_RUN "abi_callee_saved_registers", test_abi_callee_saved_registers

    TEST_SUITE_END
    FN_EPILOGUE 0
