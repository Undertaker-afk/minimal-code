; ============================================================================
; src/crypto_hash/hkdf.asm — RFC 5869 HKDF & RFC 8446 TLS 1.3 Key Schedule
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; Exports:
;   hkdf_extract               - RFC 5869 HKDF-Extract(salt, ikm) -> prk32
;   hkdf_expand                - RFC 5869 HKDF-Expand(prk, info, okm, okm_len)
;   hkdf_expand_label          - RFC 8446 §7.1 HKDF-Expand-Label
;   tls13_derive_secret        - RFC 8446 Derive-Secret from 32B transcript hash
;   derive_secret              - Alias for tls13_derive_secret
;   tls13_derive_secret_msg    - Derive-Secret hashing raw transcript messages
;   tls13_derive_traffic_keys  - Derive AEAD key ("key") and 12B IV ("iv")
;   tls13_finished_key         - Derive 32B Finished key ("finished")
;   tls13_key_update_secret    - Derive next traffic secret ("traffic upd")
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_HKDF
%include "crypto_hash.inc"

section .rodata
_tls13_prefix:      db "tls13 "
_tls13_lbl_key:     db "key"
_tls13_lbl_iv:      db "iv"
_tls13_lbl_fin:     db "finished"
_tls13_lbl_upd:     db "traffic upd"

section .text
global hkdf_extract
global hkdf_expand
global hkdf_expand_label
global tls13_derive_secret
global derive_secret
global tls13_derive_secret_msg
global tls13_derive_traffic_keys
global tls13_finished_key
global tls13_key_update_secret

; ============================================================================
; hkdf_extract(rdi = salt, rsi = salt_len, rdx = ikm, rcx = ikm_len,
;              r8 = out_prk32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 5869 §2.2 HKDF-Extract: PRK = HMAC-SHA256(salt, ikm).
;            If salt == NULL or salt_len == 0, uses 32 zero bytes as salt.
; Inputs:    rdi = salt pointer (may be NULL)
;            rsi = salt_len in bytes
;            rdx = ikm pointer (may be NULL if ikm_len == 0)
;            rcx = ikm_len in bytes
;            r8  = output 32-byte PRK buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11, xmm0 (flags)
; Stack:     CH_PROLOGUE 32 (zero_salt[32])
; ============================================================================
hkdf_extract:
    CH_PROLOGUE 32
    test r8, r8
    jz .inval
    test rcx, rcx
    jz .ikm_ok
    test rdx, rdx
    jz .inval

.ikm_ok:
    test rdi, rdi
    jz .use_zero_salt
    test rsi, rsi
    jz .use_zero_salt

    call hmac_sha256
    CH_EPILOGUE 32

.use_zero_salt:
    pxor xmm0, xmm0
    movdqu [rbp + 0], xmm0
    movdqu [rbp + 16], xmm0

    lea rdi, [rbp + 0]
    mov rsi, HKDF_HASH_LEN
    call hmac_sha256
    CH_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 32

; ============================================================================
; hkdf_expand(rdi = prk, rsi = prk_len, rdx = info, rcx = info_len,
;             r8 = okm, r9 = okm_len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 5869 §2.3 HKDF-Expand: generates okm_len bytes (up to 8160).
; Inputs:    rdi = PRK pointer
;            rsi = PRK length in bytes
;            rdx = info pointer (may be NULL if info_len == 0)
;            rcx = info_len in bytes
;            r8  = output OKM buffer
;            r9  = requested okm_len (0 <= okm_len <= 8160)
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 320
; ============================================================================
hkdf_expand:
    CH_PROLOGUE 320
    cmp r9, HKDF_MAX_OKM_LEN
    ja .inval
    test r9, r9
    jz .ok

    test r8, r8
    jz .inval
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .info_ok
    test rdx, rdx
    jz .inval

.info_ok:
    mov [rbp + 256], rdi            ; prk
    mov [rbp + 264], rsi            ; prk_len
    mov [rbp + 272], rdx            ; info
    mov [rbp + 280], rcx            ; info_len
    mov [rbp + 288], r8             ; okm
    mov [rbp + 296], r9             ; total okm_len

    mov r12, 1                      ; block counter i = 1..N
    xor r13, r13                    ; okm write offset

.expand_loop:
    lea rdi, [rbp + 0]
    mov rsi, [rbp + 256]
    mov rdx, [rbp + 264]
    call hmac_sha256_init
    test rax, rax
    js .err_wipe

    cmp r12, 1
    jbe .feed_info
    lea rdi, [rbp + 0]
    lea rsi, [rbp + 224]
    mov rdx, HKDF_HASH_LEN
    call hmac_sha256_update
    test rax, rax
    js .err_wipe

.feed_info:
    mov rdx, [rbp + 280]
    test rdx, rdx
    jz .feed_counter
    lea rdi, [rbp + 0]
    mov rsi, [rbp + 272]
    call hmac_sha256_update
    test rax, rax
    js .err_wipe

.feed_counter:
    mov [rbp + 304], r12b
    lea rdi, [rbp + 0]
    lea rsi, [rbp + 304]
    mov rdx, 1
    call hmac_sha256_update
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    lea rsi, [rbp + 224]
    call hmac_sha256_final
    test rax, rax
    js .err_wipe

    mov r14, [rbp + 296]
    sub r14, r13
    cmp r14, HKDF_HASH_LEN
    jbe .copy_chunk
    mov r14, HKDF_HASH_LEN

.copy_chunk:
    mov rdi, [rbp + 288]
    add rdi, r13
    lea rsi, [rbp + 224]
    mov rdx, r14
    call aegis_memcpy

    add r13, r14
    inc r12
    cmp r13, [rbp + 296]
    jb .expand_loop

    lea rdi, [rbp + 0]
    mov rsi, 320
    call crypto_zeroize

.ok:
    xor eax, eax
    CH_EPILOGUE 320

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 320

.err_wipe:
    mov r15, rax
    lea rdi, [rbp + 0]
    mov rsi, 320
    call crypto_zeroize
    mov rax, r15
    CH_EPILOGUE 320

; ============================================================================
; hkdf_expand_label(rdi = secret, rsi = label, rdx = label_len,
;                   rcx = context_hash, r8 = ctx_len, r9 = out,
;                   [rsp + 8] = out_len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 8446 §7.1 HKDF-Expand-Label:
;              HkdfLabel = uint16(out_len) ||
;                          uint8(6 + label_len) || "tls13 " || label ||
;                          uint8(ctx_len) || context_hash
;              out = HKDF-Expand(secret, 32, HkdfLabel, out_len)
; Inputs:    rdi = secret (32 bytes)
;            rsi = label pointer
;            rdx = label_len (<= 249)
;            rcx = context_hash pointer (may be NULL if ctx_len == 0)
;            r8  = ctx_len (<= 255)
;            r9  = output buffer
;            [rsp + 8] = out_len (<= 8160)
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 560
; ============================================================================
hkdf_expand_label:
    mov r10, [rsp + 8]              ; 7th arg: out_len (load before CH_PROLOGUE!)
    CH_PROLOGUE 560

    test rdi, rdi
    jz .inval
    cmp rdx, TLS13_MAX_LABEL_LEN
    ja .inval
    test rdx, rdx
    jz .lbl_ok
    test rsi, rsi
    jz .inval
.lbl_ok:
    cmp r8, TLS13_MAX_CONTEXT_LEN
    ja .inval
    test r8, r8
    jz .ctx_ok
    test rcx, rcx
    jz .inval
.ctx_ok:
    cmp r10, HKDF_MAX_OKM_LEN
    ja .inval
    test r10, r10
    jz .ok
    test r9, r9
    jz .inval

    mov [rbp + 528], rdi            ; secret
    mov [rbp + 536], rsi            ; label
    mov [rbp + 544], rdx            ; label_len
    mov [rbp + 552], rcx            ; context_hash
    mov rbx, r8                     ; ctx_len
    mov r12, r9                     ; out
    mov r13, r10                    ; out_len

    ; 1. uint16(out_len) big-endian
    mov eax, r13d
    xchg al, ah
    mov [rbp + 0], ax

    ; 2. uint8(6 + label_len) + "tls13 "
    mov rax, [rbp + 544]
    add al, TLS13_LABEL_PREFIX_LEN
    mov [rbp + 2], al

    lea rdi, [rbp + 3]
    lea rsi, [rel _tls13_prefix]
    mov rdx, TLS13_LABEL_PREFIX_LEN
    call aegis_memcpy

    mov r14, 9                      ; cursor = 2 + 1 + 6

    ; 3. label[0..label_len-1]
    mov rdx, [rbp + 544]
    test rdx, rdx
    jz .write_ctx
    lea rdi, [rbp + r14]
    mov rsi, [rbp + 536]
    call aegis_memcpy
    add r14, [rbp + 544]

.write_ctx:
    ; 4. uint8(ctx_len) + context_hash[0..ctx_len-1]
    mov [rbp + r14], bl
    inc r14
    test rbx, rbx
    jz .call_expand
    lea rdi, [rbp + r14]
    mov rsi, [rbp + 552]
    mov rdx, rbx
    call aegis_memcpy
    add r14, rbx

.call_expand:
    mov rdi, [rbp + 528]            ; prk = secret
    mov rsi, HKDF_HASH_LEN          ; prk_len = 32
    lea rdx, [rbp + 0]              ; info = HkdfLabel
    mov rcx, r14                    ; info_len = r14
    mov r8, r12                     ; okm = out
    mov r9, r13                     ; okm_len = out_len
    call hkdf_expand
    mov r15, rax

    lea rdi, [rbp + 0]
    mov rsi, 560
    call crypto_zeroize

    mov rax, r15
    CH_EPILOGUE 560

.ok:
    xor eax, eax
    CH_EPILOGUE 560

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 560

; ============================================================================
; tls13_derive_secret(rdi = secret, rsi = label, rdx = label_len,
;                     rcx = transcript_hash32, r8 = out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 8446 §7.1 Derive-Secret(Secret, Label, Transcript-Hash):
;            HKDF-Expand-Label(secret, label, label_len, transcript_hash, 32, out, 32)
; Inputs:    rdi = secret (32 bytes)
;            rsi = label pointer
;            rdx = label_len
;            rcx = 32-byte transcript hash
;            r8  = 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0 + 16B aligned 7th-arg push
; ============================================================================
tls13_derive_secret:
derive_secret:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    test r8, r8
    jz .inval

    mov r9, r8                      ; out = out32
    mov r8, HKDF_HASH_LEN           ; ctx_len = 32
    ; rdi=secret, rsi=label, rdx=label_len, rcx=transcript_hash32 already set
    sub rsp, 8                      ; maintain 16-byte alignment with push below
    push HKDF_HASH_LEN              ; 7th arg: out_len = 32
    call hkdf_expand_label
    add rsp, 16
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; tls13_derive_secret_msg(rdi = secret, rsi = label, rdx = label_len,
;                         rcx = messages, r8 = msg_len, r9 = out32) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Computes Transcript-Hash = SHA256(messages, msg_len) and then
;            calls tls13_derive_secret(secret, label, label_len, hash, out32).
; Inputs:    rdi = secret (32 bytes)
;            rsi = label pointer
;            rdx = label_len
;            rcx = raw handshake transcript messages
;            r8  = msg_len in bytes
;            r9  = 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 32 (transcript_hash[32])
; ============================================================================
tls13_derive_secret_msg:
    CH_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test r9, r9
    jz .inval

    mov r12, rdi                    ; secret
    mov r13, rsi                    ; label
    mov r14, rdx                    ; label_len
    mov r15, r9                     ; out32

    mov rdi, rcx                    ; messages
    mov rsi, r8                     ; msg_len
    lea rdx, [rbp + 0]              ; transcript_hash[32]
    call sha256_hash
    test rax, rax
    js .err_wipe

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    lea rcx, [rbp + 0]
    mov r8, r15
    call tls13_derive_secret
    mov r12, rax

    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize

    mov rax, r12
    CH_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 32

.err_wipe:
    mov r12, rax
    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize
    mov rax, r12
    CH_EPILOGUE 32

; ============================================================================
; tls13_derive_traffic_keys(rdi = traffic_secret32, rsi = key_out,
;                           rdx = key_len, rcx = iv_out12) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 8446 §7.3 derives AEAD traffic key and 12-byte IV:
;              key = HKDF-Expand-Label(secret, "key", "", key_len)
;              iv  = HKDF-Expand-Label(secret, "iv",  "", 12)
; Inputs:    rdi = 32-byte traffic secret
;            rsi = output key buffer (key_len bytes, e.g. 16 or 32)
;            rdx = key_len (1..32)
;            rcx = output 12-byte IV buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
tls13_derive_traffic_keys:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    test rdx, rdx
    jz .inval
    cmp rdx, TLS_KEY_MAX_LEN
    ja .inval

    mov r12, rdi                    ; secret
    mov r13, rsi                    ; key_out
    mov r14, rdx                    ; key_len
    mov r15, rcx                    ; iv_out12

    ; Derive key
    mov rdi, r12
    lea rsi, [rel _tls13_lbl_key]
    mov rdx, 3
    xor ecx, ecx
    xor r8d, r8d
    mov r9, r13
    sub rsp, 8
    push r14
    call hkdf_expand_label
    add rsp, 16
    test rax, rax
    js .err_out

    ; Derive IV (12 bytes)
    mov rdi, r12
    lea rsi, [rel _tls13_lbl_iv]
    mov rdx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9, r15
    sub rsp, 8
    push TLS_IV_LEN
    call hkdf_expand_label
    add rsp, 16
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    CH_EPILOGUE 0

; ============================================================================
; tls13_finished_key(rdi = base_key32, rsi = finished_key_out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 8446 §4.4.4 derives 32-byte Finished MAC key:
;              finished_key = HKDF-Expand-Label(BaseKey, "finished", "", 32)
; Inputs:    rdi = 32-byte base handshake/application secret
;            rsi = 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
tls13_finished_key:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r9, rsi
    lea rsi, [rel _tls13_lbl_fin]
    mov rdx, 8
    xor ecx, ecx
    xor r8d, r8d
    sub rsp, 8
    push HKDF_HASH_LEN
    call hkdf_expand_label
    add rsp, 16
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; tls13_key_update_secret(rdi = current_secret32, rsi = next_secret_out32)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   RFC 8446 §7.2 derives next-epoch application traffic secret:
;              secret_N+1 = HKDF-Expand-Label(secret_N, "traffic upd", "", 32)
; Inputs:    rdi = 32-byte current traffic secret
;            rsi = 32-byte output next traffic secret
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
tls13_key_update_secret:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r9, rsi
    lea rsi, [rel _tls13_lbl_upd]
    mov rdx, 11
    xor ecx, ecx
    xor r8d, r8d
    sub rsp, 8
    push HKDF_HASH_LEN
    call hkdf_expand_label
    add rsp, 16
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0
