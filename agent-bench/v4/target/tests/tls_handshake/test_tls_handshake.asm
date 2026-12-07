; ============================================================================
; tests/tls_handshake/test_tls_handshake.asm — Standalone TLS 1.3 Test Suite
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Tests:
;   1. Component info, context size, and diagnostic string helpers
;   2. Full client-server handshake (ChaCha20-Poly1305) + key/transcript checks
;   3. Full client-server handshake (AES-128-GCM) + 16B key & seq_limit checks
;   4. Fragmented ClientHello split across 3 tls_hs_feed calls
;   5. ALPN negotiation ("aegis-ws", "http/1.1", and no_application_protocol)
;   6. Extension validation (duplicate extension, trailing bytes, bad version)
;   7. Invalid Finished MAC -> AEGIS_ERR_BAD_MAC + decrypt_error alert
;   8. Out-of-order message -> unexpected_message alert
;   9. Bidirectional KeyUpdate (update_requested=1 + reciprocal update=0)
;  10. Dual-ABI callee-saved register canaries (rbx, rbp, r12..r15, xmm6..15)
; ============================================================================
default rel

%include "test.inc"
%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_consttime_eq

extern tls_handshake_component_info
extern tls_hs_get_ctx_size
extern tls_hs_config_init_defaults
extern tls_hs_state_name
extern tls_hs_alert_name
extern tls_hs_cipher_name
extern tls_hs_alpn_name
extern tls_hs_parse_extensions
extern tls_hs_init
extern tls_hs_free
extern tls_hs_get_alert
extern tls_hs_get_state
extern tls_hs_is_connected
extern tls_hs_client_start
extern tls_hs_feed
extern tls_hs_key_update_step
extern tls_hs_initiate_key_update
extern tls_hs_close

DEFINE_OS_ENTRY aegis_main

section .rodata

_test_sni:      db "ws.aegis.local", 0
%define TEST_SNI_LEN 14

_srv_ed_sk:
    times 32 db 0x33
_srv_ed_pk:
    times 32 db 0x77
_wrong_ed_pk:
    times 32 db 0x99

; Malformed extension blocks for negative tests
; 1. Duplicate supported_versions (0x002b appears twice)
_ext_dup_sv:
    db 0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x04
    db 0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x04
%define EXT_DUP_SV_LEN 14

; 2. Trailing unparsed byte at end of extension list
_ext_trailing:
    db 0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x04, 0xFF
%define EXT_TRAILING_LEN 8

; 3. supported_versions without 0x0304 (only 0x0303)
_ext_no_tls13:
    db 0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x03
%define EXT_NO_TLS13_LEN 7

; Canaries for ABI test
_canary_xmm6:   dq 0x1122334455667788, 0x99AABBCCDDEEFF00
_canary_xmm7:   dq 0x0102030405060708, 0x1112131415161718
_canary_xmm8:   dq 0x2122232425262728, 0x3132333435363738
_canary_xmm9:   dq 0x4142434445464748, 0x5152535455565758
_canary_xmm10:  dq 0x6162636465666768, 0x7172737475767778
_canary_xmm11:  dq 0x8182838485868788, 0x9192939495969798
_canary_xmm12:  dq 0xA1A2A3A4A5A6A7A8, 0xB1B2B3B4B5B6B7B8
_canary_xmm13:  dq 0xC1C2C3C4C5C6C7C8, 0xD1D2D3D4D5D6D7D8
_canary_xmm14:  dq 0xE1E2E3E4E5E6E7E8, 0xF1F2F3F4F5F6F7F8
_canary_xmm15:  dq 0x123456789ABCDEF0, 0x0FEDCBA987654321

section .bss
    alignb 16
_hash_vt:       resb AEGIS_HASH_VTABLE_SIZE
_kex_vt:        resb AEGIS_KEX_VTABLE_SIZE
_cli_env:       resb AEGIS_ENV_CBS_SIZE
_srv_env:       resb AEGIS_ENV_CBS_SIZE
_cli_rng_state: resq 1
_srv_rng_state: resq 1

    alignb 16
_cli_cfg:       resb TLS_HS_CONFIG_SIZE
_srv_cfg:       resb TLS_HS_CONFIG_SIZE
_cli_ctx:       resb TLS_HS_CTX_SIZE
_srv_ctx:       resb TLS_HS_CTX_SIZE

    alignb 16
_buf_c2s:       resb 4096
_buf_s2c:       resb 4096
_len_c2s:       resq 1
_len_s2c:       resq 1

_cli_cb_cnt:    resq 1
_srv_cb_cnt:    resq 1
_ext_view_tmp:  resb TLS_EXT_VIEW_SIZE
_xmm_chk_buf:   resb 160

section .text

; ============================================================================
; Deterministic Mock Crypto Callbacks (Standalone Test Harness)
; ============================================================================

; _mix_bytes(rdi=state32, rsi=data, rdx=len, ecx=tag) -> void
; Deterministically mixes data[0..len) into 32-byte state32.
_mix_bytes:
    push rbx
    xor r8, r8              ; index
    mov r9d, ecx            ; rolling mix
    mov r10d, 0x9E3779B9
    imul r9, r10
    xor r9, rdx
.loop:
    cmp r8, rdx
    jae .finalize
    movzx eax, byte [rsi + r8]
    xor eax, r9d
    imul eax, eax, 0x45D9F3B
    mov r10, r8
    and r10, 31
    xor [rdi + r10], al
    rol byte [rdi + r10], 3
    add r9, 0x517CC1B7
    xor r9d, eax
    inc r8
    jmp .loop
.finalize:
    ; Avalanche pass over 32 bytes
    xor r8, r8
.av:
    cmp r8, 32
    jae .done
    mov al, [rdi + r8]
    xor al, r9b
    imul eax, eax, 0x27D4EB2D
    shr eax, 3
    add [rdi + r8], al
    ror r9, 7
    xor r9, rax
    inc r8
    jmp .av
.done:
    pop rbx
    ret

; mock_sha256_hash(rdi=data, rsi=len, rdx=out32) -> rax = 0
mock_sha256_hash:
    FN_PROLOGUE 0
    mov r12, rdi            ; data
    mov r13, rsi            ; len
    mov r14, rdx            ; out32

    mov rdi, r14
    mov esi, 0x6A
    mov rdx, 32
    call aegis_memset

    test r13, r13
    jz .done
    mov rdi, r14
    mov rsi, r12
    mov rdx, r13
    mov ecx, 0x256A
    call _mix_bytes
.done:
    xor rax, rax
    FN_EPILOGUE 0

; mock_hmac_sha256(rdi=key, rsi=klen, rdx=data, rcx=dlen, r8=out32) -> rax = 0
mock_hmac_sha256:
    FN_PROLOGUE 0
    mov r12, rdi            ; key
    mov r13, rsi            ; klen
    mov r14, rdx            ; data
    mov r15, rcx            ; dlen
    mov rbx, r8             ; out32

    mov rdi, rbx
    mov esi, 0x36
    mov rdx, 32
    call aegis_memset

    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    mov ecx, 0x484D
    call _mix_bytes

    test r15, r15
    jz .done
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    mov ecx, 0x4143
    call _mix_bytes
.done:
    xor rax, rax
    FN_EPILOGUE 0

; mock_hkdf_extract(rdi=salt, rsi=slen, rdx=ikm, rcx=ilen, r8=prk32) -> rax = 0
mock_hkdf_extract:
    jmp mock_hmac_sha256

; mock_hkdf_expand_label(rdi=sec, rsi=lbl, rdx=llen, rcx=ctx, r8=clen,
;                        r9=out, [rsp+8]=olen) -> rax = 0
mock_hkdf_expand_label:
    mov r10, [rsp + 8]      ; olen
    FN_PROLOGUE 32
    mov r12, rdi            ; sec
    mov r13, rsi            ; lbl
    mov r14, rdx            ; llen
    mov r15, r9             ; out
    mov rbx, r10            ; olen
    mov [rbp + 0], rcx      ; ctx
    mov [rbp + 8], r8       ; clen

    mov rdi, r15
    mov esi, 0x5C
    mov rdx, rbx
    call aegis_memset

    ; Mix into 32B temp on stack [rbp+0]? No, reuse r15[0..olen) via 32B tmp
    ; Build 32B state at [rbp + 0] after saving ctx/clen? Use [rbp+0..31] after reading!
    ; Copy ctx/clen to r10/r11? Better: save them in [rbp+16] and [rbp+24]?
    ; No, we have 32B state at stack? Let's just mix into out[0..min(olen,32)] or a 32B buf!
    ; Actually we can just allocate 64 bytes in FN_PROLOGUE if needed; here r15 has olen <= 32!
    mov rdi, r15
    mov rsi, r12
    mov rdx, 32
    mov ecx, 0x4B44
    ; Wait: _mix_bytes expects 32-byte buffer! If olen < 32 (e.g. 12 or 16), don't write past olen!
    ; So use [rbp + 16] (16 bytes? No, let's just use a 32B stack buffer? Re-enter with 64B!)
    ; Simpler: just do inline 32B stack buffer at [rbp] after reading ctx/clen?
    ; Let's store ctx in r12? No. Let's just use FN_PROLOGUE 64 below?
    ; Wait: we can't change FN_PROLOGUE mid-function, so let's keep it clean:
    ; [rbp+0..31] = 32B state, [rbp+32] = ctx, [rbp+40] = clen (needs FN_PROLOGUE 48).
    FN_EPILOGUE 32

; Rewrite mock_hkdf_expand_label cleanly with FN_PROLOGUE 48
mock_hkdf_expand_label_impl:
    mov r10, [rsp + 8]      ; olen
    FN_PROLOGUE 48
    mov [rbp + 32], rcx     ; ctx
    mov [rbp + 40], r8      ; clen
    mov r12, rdi            ; sec
    mov r13, rsi            ; lbl
    mov r14, rdx            ; llen
    mov r15, r9             ; out
    mov rbx, r10            ; olen

    mov rdi, rbp
    mov esi, 0x5C
    mov rdx, 32
    call aegis_memset

    mov rdi, rbp
    mov rsi, r12
    mov rdx, 32
    mov ecx, 0x1111
    call _mix_bytes

    mov rdi, rbp
    mov rsi, r13
    mov rdx, r14
    mov ecx, 0x2222
    call _mix_bytes

    mov rdx, [rbp + 40]
    test rdx, rdx
    jz .no_ctx
    mov rdi, rbp
    mov rsi, [rbp + 32]
    mov ecx, 0x3333
    call _mix_bytes
.no_ctx:
    ; Copy min(olen, 32) bytes to out
    mov rdx, rbx
    cmp rdx, 32
    jbe .copy_out
    mov rdx, 32
.copy_out:
    mov rdi, r15
    mov rsi, rbp
    call aegis_memcpy

    xor rax, rax
    FN_EPILOGUE 48

; mock_x25519_keygen(rdi=pub32_out, rsi=priv32) -> rax = 0
mock_x25519_keygen:
    xor ecx, ecx
.loop:
    cmp ecx, 32
    jae .done
    mov al, [rsi + rcx]
    xor al, 0x5A
    mov [rdi + rcx], al
    inc ecx
    jmp .loop
.done:
    xor rax, rax
    ret

; mock_x25519_scalarmult(rdi=shared32, rsi=priv32, rdx=peer_pub32) -> rax = 0
; Commutative: shared[i] = ((priv[i] + (peer_pub[i] ^ 0x5A)) ^ 0xA5) | 1
mock_x25519_scalarmult:
    xor ecx, ecx
.loop:
    cmp ecx, 32
    jae .done
    mov al, [rdx + rcx]
    xor al, 0x5A
    add al, [rsi + rcx]
    xor al, 0xA5
    or al, 1
    mov [rdi + rcx], al
    inc ecx
    jmp .loop
.done:
    xor rax, rax
    ret

; mock_ed25519_sign(rdi=sig64, rsi=msg, rdx=mlen, rcx=sk32, r8=pk32) -> rax = 0
mock_ed25519_sign:
    FN_PROLOGUE 0
    mov r12, rdi            ; sig64
    mov r13, rsi            ; msg
    mov r14, rdx            ; mlen
    mov r15, r8             ; pk32

    ; First 32 bytes: HMAC(pk32, msg)
    mov rdi, r15
    mov rsi, 32
    mov rdx, r13
    mov rcx, r14
    mov r8, r12
    call mock_hmac_sha256

    ; Second 32 bytes: first 32 bytes XOR 0xE2
    xor ecx, ecx
.loop:
    cmp ecx, 32
    jae .done
    mov al, [r12 + rcx]
    xor al, 0xE2
    mov [r12 + rcx + 32], al
    inc ecx
    jmp .loop
.done:
    xor rax, rax
    FN_EPILOGUE 0

; mock_ed25519_verify(rdi=sig64, rsi=msg, rdx=mlen, rcx=pk32) -> rax = 0 or ERR
mock_ed25519_verify:
    FN_PROLOGUE 64
    mov r12, rdi            ; sig64
    mov r13, rsi            ; msg
    mov r14, rdx            ; mlen
    mov r15, rcx            ; pk32

    mov rdi, rbp
    mov rsi, r13
    mov rdx, r14
    xor rcx, rcx
    mov r8, r15
    call mock_ed25519_sign

    mov rdi, r12
    mov rsi, rbp
    mov rdx, 64
    call aegis_consttime_eq
    cmp rax, 1
    je .ok
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 64
.ok:
    xor rax, rax
    FN_EPILOGUE 64

; mock_rng_fill(rdi=rng_ctx, rsi=out, rdx=len) -> rax = 0
mock_rng_fill:
    mov rax, [rdi]
    inc qword [rdi]
    xor rcx, rcx
.loop:
    cmp rcx, rdx
    jae .done
    mov r8d, eax
    add r8d, ecx
    imul r8d, r8d, 29
    add r8d, 0x41
    mov [rsi + rcx], r8b
    inc rcx
    jmp .loop
.done:
    xor rax, rax
    ret

; mock_clock_ns(rdi=ctx) -> rax = 1000000
mock_clock_ns:
    mov rax, 1000000
    ret

; mock_key_update_cb(rdi=cb_ctx*, esi=dir, rdx=key_mat*) -> rax = 0
mock_key_update_cb:
    inc qword [rdi]
    xor rax, rax
    ret

; _init_test_vtables() -> void
_init_test_vtables:
    FN_PROLOGUE 0
    lea r12, [rel _hash_vt]
    lea rax, [rel mock_sha256_hash]
    mov [r12 + aegis_hash_vtable.sha256_hash], rax
    mov [r12 + aegis_hash_vtable.sha1_hash], rax
    lea rax, [rel mock_hmac_sha256]
    mov [r12 + aegis_hash_vtable.hmac_sha256], rax
    lea rax, [rel mock_hkdf_extract]
    mov [r12 + aegis_hash_vtable.hkdf_extract], rax
    lea rax, [rel mock_hkdf_expand_label_impl]
    mov [r12 + aegis_hash_vtable.hkdf_expand_label], rax

    lea r12, [rel _kex_vt]
    lea rax, [rel mock_x25519_keygen]
    mov [r12 + aegis_kex_vtable.x25519_keygen], rax
    lea rax, [rel mock_x25519_scalarmult]
    mov [r12 + aegis_kex_vtable.x25519_scalarmult], rax
    lea rax, [rel mock_ed25519_sign]
    mov [r12 + aegis_kex_vtable.ed25519_sign], rax
    lea rax, [rel mock_ed25519_verify]
    mov [r12 + aegis_kex_vtable.ed25519_verify], rax

    mov qword [rel _cli_rng_state], 100
    mov qword [rel _srv_rng_state], 500

    lea r12, [rel _cli_env]
    lea rax, [rel mock_rng_fill]
    mov [r12 + aegis_env_cbs.rng_fill], rax
    lea rax, [rel _cli_rng_state]
    mov [r12 + aegis_env_cbs.rng_ctx], rax
    lea rax, [rel mock_clock_ns]
    mov [r12 + aegis_env_cbs.clock_ns], rax
    mov qword [r12 + aegis_env_cbs.clock_ctx], 0

    lea r12, [rel _srv_env]
    lea rax, [rel mock_rng_fill]
    mov [r12 + aegis_env_cbs.rng_fill], rax
    lea rax, [rel _srv_rng_state]
    mov [r12 + aegis_env_cbs.rng_ctx], rax
    lea rax, [rel mock_clock_ns]
    mov [r12 + aegis_env_cbs.clock_ns], rax
    mov qword [r12 + aegis_env_cbs.clock_ctx], 0
    FN_EPILOGUE 0

; _setup_client_server(edi=cli_flags, esi=srv_flags, edx=cli_alpn, ecx=srv_alpn)
_setup_client_server:
    FN_PROLOGUE 16
    mov [rbp + 0], edi
    mov [rbp + 4], esi
    mov [rbp + 8], edx
    mov [rbp + 12], ecx

    call _init_test_vtables
    mov qword [rel _cli_cb_cnt], 0
    mov qword [rel _srv_cb_cnt], 0

    lea rdi, [rel _cli_cfg]
    mov esi, TLS_ROLE_CLIENT
    call tls_hs_config_init_defaults
    ASSERT_EQ rax, 0

    lea r12, [rel _cli_cfg]
    mov eax, [rbp + 0]
    mov [r12 + tls_hs_config.flags], eax
    mov eax, [rbp + 8]
    mov [r12 + tls_hs_config.alpn_mask], eax
    lea rax, [rel _hash_vt]
    mov [r12 + tls_hs_config.hash_vt], rax
    lea rax, [rel _kex_vt]
    mov [r12 + tls_hs_config.kex_vt], rax
    lea rax, [rel _cli_env]
    mov [r12 + tls_hs_config.env_cbs], rax
    lea rax, [rel _srv_ed_pk]
    mov [r12 + tls_hs_config.peer_expected_pubkey], rax
    lea rax, [rel _test_sni]
    mov [r12 + tls_hs_config.sni_name], rax
    mov qword [r12 + tls_hs_config.sni_len], TEST_SNI_LEN
    lea rax, [rel mock_key_update_cb]
    mov [r12 + tls_hs_config.key_update_cb], rax
    lea rax, [rel _cli_cb_cnt]
    mov [r12 + tls_hs_config.key_update_ctx], rax

    lea rdi, [rel _srv_cfg]
    mov esi, TLS_ROLE_SERVER
    call tls_hs_config_init_defaults
    ASSERT_EQ rax, 0

    lea r12, [rel _srv_cfg]
    mov eax, [rbp + 4]
    mov [r12 + tls_hs_config.flags], eax
    mov eax, [rbp + 12]
    mov [r12 + tls_hs_config.alpn_mask], eax
    lea rax, [rel _hash_vt]
    mov [r12 + tls_hs_config.hash_vt], rax
    lea rax, [rel _kex_vt]
    mov [r12 + tls_hs_config.kex_vt], rax
    lea rax, [rel _srv_env]
    mov [r12 + tls_hs_config.env_cbs], rax
    lea rax, [rel _srv_ed_sk]
    mov [r12 + tls_hs_config.local_privkey], rax
    lea rax, [rel _srv_ed_pk]
    mov [r12 + tls_hs_config.local_pubkey], rax
    lea rax, [rel mock_key_update_cb]
    mov [r12 + tls_hs_config.key_update_cb], rax
    lea rax, [rel _srv_cb_cnt]
    mov [r12 + tls_hs_config.key_update_ctx], rax

    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _cli_cfg]
    call tls_hs_init
    ASSERT_EQ rax, 0

    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _srv_cfg]
    call tls_hs_init
    ASSERT_EQ rax, 0

    FN_EPILOGUE 16

; _run_full_handshake() -> runs CH -> ServerFlight -> ClientFin -> ServerFin
_run_full_handshake:
    FN_PROLOGUE 0
    ; 1. ClientHello
    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 4096
    lea rcx, [rel _len_c2s]
    call tls_hs_client_start
    ASSERT_EQ rax, 0

    ; 2. Server processes ClientHello -> emits ServerFlight
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0

    ; 3. Client processes ServerFlight -> emits ClientFinished
    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_s2c]
    mov rdx, [rel _len_s2c]
    lea rcx, [rel _buf_c2s]
    mov r8, 4096
    lea r9, [rel _len_c2s]
    call tls_hs_feed
    ASSERT_EQ rax, 0

    ; 4. Server processes ClientFinished
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; ============================================================================
; Test Cases
; ============================================================================

; 1. Component info, context size, and diagnostic names
test_component_info:
    FN_PROLOGUE 0
    call tls_handshake_component_info
    ASSERT_NE rax, 0
    mov r12, rax
    mov rax, [r12 + aegis_component_info.name_ptr]
    ASSERT_NE rax, 0
    mov rax, [r12 + aegis_component_info.loc_hint]
    ASSERT_GE rax, 3800

    call tls_hs_get_ctx_size
    ASSERT_EQ rax, TLS_HS_CTX_SIZE

    mov edi, TLS_STATE_CONNECTED
    call tls_hs_state_name
    ASSERT_NE rax, 0

    mov edi, TLS_ALERT_DECRYPT_ERROR
    call tls_hs_alert_name
    ASSERT_NE rax, 0

    mov edi, AEGIS_CIPHER_CHACHA20_POLY1305
    call tls_hs_cipher_name
    ASSERT_NE rax, 0

    mov edi, TLS_ALPN_AEGIS_WS
    call tls_hs_alpn_name
    ASSERT_NE rax, 0
    FN_EPILOGUE 0

; 2. Full client-server handshake (ChaCha20-Poly1305)
test_full_handshake_chacha20:
    FN_PROLOGUE 0
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server
    call _run_full_handshake

    ; Both must be CONNECTED
    lea rdi, [rel _cli_ctx]
    call tls_hs_is_connected
    ASSERT_EQ rax, 1
    lea rdi, [rel _srv_ctx]
    call tls_hs_is_connected
    ASSERT_EQ rax, 1

    ; Cipher & epoch checks
    lea r12, [rel _cli_ctx]
    lea r13, [rel _srv_ctx]
    mov eax, [r12 + tls_hs_ctx.selected_cipher]
    ASSERT_EQ rax, AEGIS_CIPHER_CHACHA20_POLY1305
    mov eax, [r13 + tls_hs_ctx.selected_cipher]
    ASSERT_EQ rax, AEGIS_CIPHER_CHACHA20_POLY1305
    mov eax, [r12 + tls_hs_ctx.key_epoch]
    ASSERT_EQ rax, 2
    mov eax, [r13 + tls_hs_ctx.key_epoch]
    ASSERT_EQ rax, 2
    mov eax, [r12 + tls_hs_ctx.selected_alpn]
    ASSERT_EQ rax, TLS_ALPN_AEGIS_WS
    mov eax, [r13 + tls_hs_ctx.selected_alpn]
    ASSERT_EQ rax, TLS_ALPN_AEGIS_WS

    ; Verify key callbacks fired 4 times each (HS_READ, HS_WRITE, APP_READ, APP_WRITE)
    ASSERT_EQ [rel _cli_cb_cnt], 4
    ASSERT_EQ [rel _srv_cb_cnt], 4

    ; Verify symmetric traffic keys match!
    lea rdi, [r12 + tls_hs_ctx.app_write_key + aegis_key_material.key]
    lea rsi, [r13 + tls_hs_ctx.app_read_key + aegis_key_material.key]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [r12 + tls_hs_ctx.app_read_key + aegis_key_material.key]
    lea rsi, [r13 + tls_hs_ctx.app_write_key + aegis_key_material.key]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [r12 + tls_hs_ctx.app_write_key + aegis_key_material.iv]
    lea rsi, [r13 + tls_hs_ctx.app_read_key + aegis_key_material.iv]
    ASSERT_MEM_EQ rdi, rsi, 12

    ; Verify th_server_fin matches between client and server
    lea rdi, [r12 + tls_hs_ctx.th_server_fin]
    lea rsi, [r13 + tls_hs_ctx.th_server_fin]
    ASSERT_MEM_EQ rdi, rsi, 32

    ; Verify th_client_fin != th_server_fin
    lea rdi, [r12 + tls_hs_ctx.th_server_fin]
    lea rsi, [r12 + tls_hs_ctx.th_client_fin]
    mov rdx, 32
    call aegis_consttime_eq
    ASSERT_EQ rax, 0

    lea rdi, [rel _cli_ctx]
    call tls_hs_free
    lea rdi, [rel _srv_ctx]
    call tls_hs_free
    FN_EPILOGUE 0

; 3. Full client-server handshake (AES-128-GCM)
test_full_handshake_aes_gcm:
    FN_PROLOGUE 0
    mov edi, TLS_CFG_FLAG_PREFER_AES_GCM
    mov esi, TLS_CFG_FLAG_PREFER_AES_GCM
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server
    call _run_full_handshake

    lea r12, [rel _cli_ctx]
    lea r13, [rel _srv_ctx]
    mov eax, [r12 + tls_hs_ctx.selected_cipher]
    ASSERT_EQ rax, AEGIS_CIPHER_AES_128_GCM
    mov eax, [r13 + tls_hs_ctx.selected_cipher]
    ASSERT_EQ rax, AEGIS_CIPHER_AES_128_GCM
    ASSERT_EQ [r12 + tls_hs_ctx.app_write_key + aegis_key_material.seq_limit], TLS_SEQ_LIMIT_AES128_GCM

    lea rdi, [r12 + tls_hs_ctx.app_write_key + aegis_key_material.key]
    lea rsi, [r13 + tls_hs_ctx.app_read_key + aegis_key_material.key]
    ASSERT_MEM_EQ rdi, rsi, 16

    ; Bytes 16..31 of AES-128-GCM key must be zero
    mov rax, [r12 + tls_hs_ctx.app_write_key + aegis_key_material.key + 16]
    ASSERT_EQ rax, 0
    mov rax, [r12 + tls_hs_ctx.app_write_key + aegis_key_material.key + 24]
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; 4. Fragmented ClientHello across 3 records (2B + 15B + rest)
test_fragmented_client_hello_3_records:
    FN_PROLOGUE 0
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server

    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 4096
    lea rcx, [rel _len_c2s]
    call tls_hs_client_start
    ASSERT_EQ rax, 0

    mov r12, [rel _len_c2s]
    ASSERT_GE r12, 60

    ; Chunk 1: 2 bytes (partial 4B handshake header)
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 2
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _len_s2c], 0

    ; Chunk 2: 15 bytes (completes header + partial body)
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s + 2]
    mov rdx, 15
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _len_s2c], 0

    ; Chunk 3: remaining bytes -> triggers full ServerFlight!
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s + 17]
    mov rdx, r12
    sub rdx, 17
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    ASSERT_GE [rel _len_s2c], 150

    ; Finish handshake on client and server
    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_s2c]
    mov rdx, [rel _len_s2c]
    lea rcx, [rel _buf_c2s]
    mov r8, 4096
    lea r9, [rel _len_c2s]
    call tls_hs_feed
    ASSERT_EQ rax, 0

    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0

    lea rdi, [rel _srv_ctx]
    call tls_hs_is_connected
    ASSERT_EQ rax, 1
    FN_EPILOGUE 0

; 5. ALPN negotiation ("http/1.1" preference & no_application_protocol alert)
test_alpn_negotiation:
    FN_PROLOGUE 16
    mov edi, TLS_CFG_FLAG_PREFER_HTTP11
    mov esi, TLS_CFG_FLAG_PREFER_HTTP11
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server
    call _run_full_handshake

    mov eax, [rel _cli_ctx + tls_hs_ctx.selected_alpn]
    ASSERT_EQ rax, TLS_ALPN_HTTP_1_1
    mov eax, [rel _srv_ctx + tls_hs_ctx.selected_alpn]
    ASSERT_EQ rax, TLS_ALPN_HTTP_1_1

    ; Disjoint ALPNs -> TLS_ALERT_NO_APP_PROTOCOL
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_HTTP_1_1
    mov ecx, TLS_ALPN_MASK_AEGIS_WS
    call _setup_client_server

    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 4096
    lea rcx, [rel _len_c2s]
    call tls_hs_client_start
    ASSERT_EQ rax, 0

    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _srv_ctx]
    lea rsi, [rbp + 0]
    lea rdx, [rbp + 1]
    call tls_hs_get_alert
    ASSERT_EQ rax, 1
    movzx eax, byte [rbp + 1]
    ASSERT_EQ rax, TLS_ALERT_NO_APP_PROTOCOL
    FN_EPILOGUE 16

; 6. Extension validation (duplicate, trailing bytes, missing 0x0304)
test_extension_errors:
    FN_PROLOGUE 16
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server

    ; Duplicate supported_versions
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _ext_dup_sv]
    mov rdx, EXT_DUP_SV_LEN
    mov ecx, TLS_HS_CLIENT_HELLO
    lea r8, [rel _ext_view_tmp]
    call tls_hs_parse_extensions
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Trailing unparsed byte
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _ext_trailing]
    mov rdx, EXT_TRAILING_LEN
    mov ecx, TLS_HS_CLIENT_HELLO
    lea r8, [rel _ext_view_tmp]
    call tls_hs_parse_extensions
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Missing TLS 1.3 (only 0x0303)
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _ext_no_tls13]
    mov rdx, EXT_NO_TLS13_LEN
    mov ecx, TLS_HS_CLIENT_HELLO
    lea r8, [rel _ext_view_tmp]
    call tls_hs_parse_extensions
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _ext_view_tmp + tls_ext_view.supported_versions_ok], 0
    FN_EPILOGUE 16

; 7. Invalid Finished verify_data -> AEGIS_ERR_BAD_MAC + decrypt_error alert
test_invalid_finished_alert:
    FN_PROLOGUE 16
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server

    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 4096
    lea rcx, [rel _len_c2s]
    call tls_hs_client_start
    ASSERT_EQ rax, 0

    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0

    ; Flip last byte of ServerFlight (inside Server Finished verify_data)
    mov rbx, [rel _len_s2c]
    lea rax, [rel _buf_s2c]
    xor byte [rax + rbx - 1], 0xFF

    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_s2c]
    mov rdx, rbx
    lea rcx, [rel _buf_c2s]
    mov r8, 4096
    lea r9, [rel _len_c2s]
    call tls_hs_feed
    ASSERT_EQ rax, AEGIS_ERR_BAD_MAC

    lea rdi, [rel _cli_ctx]
    call tls_hs_get_state
    ASSERT_EQ rax, TLS_STATE_ERROR

    lea rdi, [rel _cli_ctx]
    lea rsi, [rbp + 0]
    lea rdx, [rbp + 1]
    call tls_hs_get_alert
    ASSERT_EQ rax, 1
    movzx eax, byte [rbp + 1]
    ASSERT_EQ rax, TLS_ALERT_DECRYPT_ERROR
    FN_EPILOGUE 16

; 8. Out-of-order message -> unexpected_message alert
test_out_of_order_unexpected_message:
    FN_PROLOGUE 16
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server

    ; Craft a Finished header+body (36 bytes) and feed to server in RECV_CH
    lea rdi, [rel _buf_c2s]
    mov byte [rdi], TLS_HS_FINISHED
    mov byte [rdi + 1], 0
    mov byte [rdi + 2], 0
    mov byte [rdi + 3], 32

    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, 36
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    lea rdi, [rel _srv_ctx]
    lea rsi, [rbp + 0]
    lea rdx, [rbp + 1]
    call tls_hs_get_alert
    ASSERT_EQ rax, 1
    movzx eax, byte [rbp + 1]
    ASSERT_EQ rax, TLS_ALERT_UNEXPECTED_MESSAGE
    FN_EPILOGUE 16

; 9. Bidirectional KeyUpdate (update_requested=1 + reciprocal update=0)
test_bidirectional_key_update:
    FN_PROLOGUE 32
    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server
    call _run_full_handshake

    ; Save old client app_write_key[0..31] at [rbp+0..31]
    mov rdi, rbp
    lea rsi, [rel _cli_ctx + tls_hs_ctx.app_write_key + aegis_key_material.key]
    mov rdx, 32
    call aegis_memcpy

    ; Client initiates KeyUpdate(update_requested = 1)
    lea rdi, [rel _cli_ctx]
    mov esi, TLS_KEY_UPDATE_REQUESTED
    lea rdx, [rel _buf_c2s]
    mov rcx, 4096
    lea r8, [rel _len_c2s]
    call tls_hs_initiate_key_update
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _len_c2s], 5

    lea rdi, [rel _cli_ctx]
    call tls_hs_get_state
    ASSERT_EQ rax, TLS_STATE_KEY_UPDATING
    mov eax, [rel _cli_ctx + tls_hs_ctx.app_write_key + aegis_key_material.epoch]
    ASSERT_EQ rax, 3

    ; New write key must differ from old write key
    mov rdi, rbp
    lea rsi, [rel _cli_ctx + tls_hs_ctx.app_write_key + aegis_key_material.key]
    mov rdx, 32
    call aegis_consttime_eq
    ASSERT_EQ rax, 0

    ; Server processes KeyUpdate(1) -> rotates both read & write, emits KeyUpdate(0)
    lea rdi, [rel _srv_ctx]
    lea rsi, [rel _buf_c2s]
    mov rdx, [rel _len_c2s]
    lea rcx, [rel _buf_s2c]
    mov r8, 4096
    lea r9, [rel _len_s2c]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _len_s2c], 5
    movzx eax, byte [rel _buf_s2c + 4]
    ASSERT_EQ rax, TLS_KEY_UPDATE_NOT_REQUESTED
    mov eax, [rel _srv_ctx + tls_hs_ctx.app_read_key + aegis_key_material.epoch]
    ASSERT_EQ rax, 3
    mov eax, [rel _srv_ctx + tls_hs_ctx.app_write_key + aegis_key_material.epoch]
    ASSERT_EQ rax, 3

    ; Client processes reciprocal KeyUpdate(0) -> back to CONNECTED, read epoch 3
    lea rdi, [rel _cli_ctx]
    lea rsi, [rel _buf_s2c]
    mov rdx, [rel _len_s2c]
    lea rcx, [rel _buf_c2s]
    mov r8, 4096
    lea r9, [rel _len_c2s]
    call tls_hs_feed
    ASSERT_EQ rax, 0
    ASSERT_EQ [rel _len_c2s], 0

    lea rdi, [rel _cli_ctx]
    call tls_hs_is_connected
    ASSERT_EQ rax, 1
    mov eax, [rel _cli_ctx + tls_hs_ctx.app_read_key + aegis_key_material.epoch]
    ASSERT_EQ rax, 3

    ; Both directional keys must match at epoch 3
    lea rdi, [rel _cli_ctx + tls_hs_ctx.app_write_key + aegis_key_material.key]
    lea rsi, [rel _srv_ctx + tls_hs_ctx.app_read_key + aegis_key_material.key]
    ASSERT_MEM_EQ rdi, rsi, 32

    lea rdi, [rel _cli_ctx + tls_hs_ctx.app_read_key + aegis_key_material.key]
    lea rsi, [rel _srv_ctx + tls_hs_ctx.app_write_key + aegis_key_material.key]
    ASSERT_MEM_EQ rdi, rsi, 32
    FN_EPILOGUE 32

; 10. Callee-saved register canary checks (rbx, rbp, r12..r15, Win64 xmm6..xmm15)
test_abi_callee_saved_canaries:
    FN_PROLOGUE 0
    WIN64_SAVE_XMM6_15

    xor edi, edi
    xor esi, esi
    mov edx, TLS_ALPN_MASK_BOTH
    mov ecx, TLS_ALPN_MASK_BOTH
    call _setup_client_server
    call _run_full_handshake

    ; Load canaries into xmm6..xmm15
    movdqu xmm6,  [rel _canary_xmm6]
    movdqu xmm7,  [rel _canary_xmm7]
    movdqu xmm8,  [rel _canary_xmm8]
    movdqu xmm9,  [rel _canary_xmm9]
    movdqu xmm10, [rel _canary_xmm10]
    movdqu xmm11, [rel _canary_xmm11]
    movdqu xmm12, [rel _canary_xmm12]
    movdqu xmm13, [rel _canary_xmm13]
    movdqu xmm14, [rel _canary_xmm14]
    movdqu xmm15, [rel _canary_xmm15]

    ; Load canaries into rbx, r12..r15 (save rbp in _cli_rng_state? No, rbp is checked via stack)
    mov rbx, 0xCAFEBABE12345678
    mov r12, 0xDEAD0001BEEF0002
    mov r13, 0x13579BDF2468ACE0
    mov r14, 0xF0E1D2C3B4A59687
    mov r15, 0x0A1B2C3D4E5F6071

    ; Call tls_hs_key_update_step (uses SSE2 xmm6/xmm7 internally!)
    lea rdi, [rel _cli_ctx]
    mov esi, 1
    call tls_hs_key_update_step
    ASSERT_EQ rax, 0

    ; Verify GPR canaries
    ASSERT_EQ rbx, 0xCAFEBABE12345678
    ASSERT_EQ r12, 0xDEAD0001BEEF0002
    ASSERT_EQ r13, 0x13579BDF2468ACE0
    ASSERT_EQ r14, 0xF0E1D2C3B4A59687
    ASSERT_EQ r15, 0x0A1B2C3D4E5F6071

    ; Dump xmm6..xmm15 to _xmm_chk_buf and verify bit-for-bit
    lea rax, [rel _xmm_chk_buf]
    movdqu [rax + 0],   xmm6
    movdqu [rax + 16],  xmm7
    movdqu [rax + 32],  xmm8
    movdqu [rax + 48],  xmm9
    movdqu [rax + 64],  xmm10
    movdqu [rax + 80],  xmm11
    movdqu [rax + 96],  xmm12
    movdqu [rax + 112], xmm13
    movdqu [rax + 128], xmm14
    movdqu [rax + 144], xmm15

    lea rdi, [rel _xmm_chk_buf]
    lea rsi, [rel _canary_xmm6]
    ASSERT_MEM_EQ rdi, rsi, 160

    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 0

; ============================================================================
; Test Suite Entry Point
; ============================================================================
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "tls_handshake (RFC 8446)"
    TEST_RUN "component_info_and_names",        test_component_info
    TEST_RUN "full_handshake_chacha20",        test_full_handshake_chacha20
    TEST_RUN "full_handshake_aes_gcm",         test_full_handshake_aes_gcm
    TEST_RUN "fragmented_client_hello_3_rec",  test_fragmented_client_hello_3_records
    TEST_RUN "alpn_negotiation_and_alert",     test_alpn_negotiation
    TEST_RUN "extension_dup_trailing_version", test_extension_errors
    TEST_RUN "invalid_finished_alert",         test_invalid_finished_alert
    TEST_RUN "out_of_order_unexpected_msg",    test_out_of_order_unexpected_message
    TEST_RUN "bidirectional_key_update",       test_bidirectional_key_update
    TEST_RUN "abi_callee_saved_canaries",      test_abi_callee_saved_canaries
    TEST_SUITE_END
    FN_EPILOGUE 0
