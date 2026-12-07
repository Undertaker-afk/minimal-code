; ============================================================================
; tls_record/inner_plaintext.asm — TLSInnerPlaintext Framing & Padding
; ============================================================================
; Implements RFC 8446 §5.4 TLSInnerPlaintext construction and parsing:
;   struct {
;       opaque content[TLSPlaintext.length];
;       ContentType type;
;       uint8 zeros[length_of_padding];
;   } TLSInnerPlaintext;
;
; Key invariants enforced:
;   - ContentType sits AFTER content and BEFORE trailing 0x00 padding bytes.
;   - Backward scan from end of decrypted buffer skips 0x00 bytes and extracts
;     the first non-zero byte as real_content_type.
;   - Payloads whose own last byte(s) are 0x00 are preserved intact because
;     real_content_type (!= 0) acts as an unambiguous delimiter.
;   - All-zero decrypted buffers (no non-zero byte) are rejected cleanly with
;     AEGIS_ERR_PROTOCOL without underflowing the scan index.
;   - Both SSE2 (16-byte pcmpeqb + pmovmskb) and scalar backward scans are
;     provided (pure baseline x86-64 + SSE2).
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "tls_record.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern tls_record_ct_is_valid_inner

section .text
global tls_inner_calc_pad
global tls_inner_build
global tls_inner_build_policy
global tls_inner_parse
global tls_inner_parse_scalar
global tls_inner_validate_ct

; ----------------------------------------------------------------------------
; tls_inner_validate_ct(edi=real_ct, rsi=content_len) -> rax = AEGIS_OK or err
; Purpose  : Validate inner ContentType and payload length per RFC 8446 §5.1/§5.4.
;            - real_ct must be Alert(21), Handshake(22), or ApplicationData(23).
;            - content_len must be <= TLS_REC_MAX_PLAINTEXT (16384).
;            - Zero-length Handshake and Alert records are forbidden (§5.1).
; Inputs   : edi = u8 real_content_type
;            rsi = size_t content_len
; Return   : rax = AEGIS_OK (0), AEGIS_ERR_PROTOCOL, or AEGIS_ERR_RECORD_OVERFLOW
; Clobbered: rcx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_inner_validate_ct:
    FN_PROLOGUE 0
    mov r12d, edi
    mov r13, rsi

    cmp r13, TLS_REC_MAX_PLAINTEXT
    ja .overflow

    mov edi, r12d
    call tls_record_ct_is_valid_inner
    test eax, eax
    jz .proto

    ; RFC 8446 §5.1: Handshake and Alert fragments MUST NOT be zero-length;
    ; ApplicationData MAY be zero-length.
    cmp r12d, TLS_CT_APPLICATION_DATA
    je .ok
    test r13, r13
    jz .proto

.ok:
    xor eax, eax
    FN_EPILOGUE 0
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_inner_calc_pad(rdi=content_len, esi=policy, edx=param, rcx=env_cbs,
;                    r8=out_pad) -> rax = AEGIS_OK or err
; Purpose  : Compute TLSInnerPlaintext zero-padding length according to policy,
;            clamped so (content_len + 1 + pad) <= TLS_REC_MAX_INNER_PT (16624).
; Inputs   : rdi = size_t content_len
;            esi = u32 policy (TLS_PAD_NONE/FIXED/BLOCK_ALIGN/JITTER)
;            edx = u32 param (pad_len, block_size, or max_jitter)
;            rcx = const aegis_env_cbs* env_cbs (nullable; used for JITTER)
;            r8  = uint64_t* out_pad
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL / AEGIS_ERR_RECORD_OVERFLOW
; Clobbered: r9, r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_inner_calc_pad:
    FN_PROLOGUE 16
    test r8, r8
    jz .inval
    cmp rdi, TLS_REC_MAX_PLAINTEXT
    ja .overflow

    mov r12, rdi            ; content_len
    mov r13d, esi           ; policy
    mov r14d, edx           ; param
    mov r15, rcx            ; env_cbs
    mov rbx, r8             ; out_pad

    ; max_pad = TLS_REC_MAX_INNER_PT - 1 - content_len (always >= 239)
    mov rax, TLS_REC_MAX_INNER_PT - 1
    sub rax, r12
    mov [rbp + 8], rax      ; save max_pad

    cmp r13d, TLS_PAD_NONE
    je .pad_none
    cmp r13d, TLS_PAD_FIXED
    je .pad_fixed
    cmp r13d, TLS_PAD_BLOCK_ALIGN
    je .pad_block
    cmp r13d, TLS_PAD_JITTER
    je .pad_jitter
    jmp .inval

.pad_none:
    xor eax, eax
    jmp .clamp

.pad_fixed:
    mov eax, r14d
    jmp .clamp

.pad_block:
    test r14d, r14d
    jz .inval
    cmp r14d, 1
    jbe .pad_none
    ; total_unpadded = content_len + 1
    lea rax, [r12 + 1]
    xor edx, edx
    mov ecx, r14d
    div rcx                 ; rdx = total_unpadded % block_size
    test rdx, rdx
    jz .pad_none
    mov eax, r14d
    sub rax, rdx            ; pad = block_size - rem
    jmp .clamp

.pad_jitter:
    test r14d, r14d
    jz .pad_none
    test r15, r15
    jz .pad_none
    mov rax, [r15 + aegis_env_cbs.rng_fill]
    test rax, rax
    jz .pad_none

    ; Deterministic RNG callback: rng_fill(rng_ctx, &rnd_u32, 4)
    mov dword [rbp], 0
    mov rdi, [r15 + aegis_env_cbs.rng_ctx]
    lea rsi, [rbp]
    mov rdx, 4
    call rax
    test rax, rax
    js .pad_none

    mov eax, [rbp]
    xor edx, edx
    lea ecx, [r14d + 1]
    div rcx                 ; rdx = rnd % (max_jitter + 1)
    mov rax, rdx

.clamp:
    mov rcx, [rbp + 8]      ; max_pad
    cmp rax, rcx
    cmova rax, rcx
    mov [rbx], rax
    xor eax, eax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_inner_build(rdi=content, rsi=clen, edx=real_ct, rcx=pad_len,
;                 r8=out, r9=out_cap) -> rax = inner_len or negative err
; Purpose  : Serialize TLSInnerPlaintext = content || real_ct(1B) || zeros[pad_len].
;            Safe if content and out alias (e.g. in-place framing) when
;            content == out.
; Inputs   : rdi = const uint8_t* content (nullable iff clen == 0)
;            rsi = size_t clen
;            edx = u8 real_ct (21=alert, 22=handshake, 23=appdata)
;            rcx = size_t pad_len
;            r8  = uint8_t* out
;            r9  = size_t out_cap
; Return   : rax = clen + 1 + pad_len on success,
;                  AEGIS_ERR_INVAL, AEGIS_ERR_PROTOCOL,
;                  AEGIS_ERR_RECORD_OVERFLOW, or AEGIS_ERR_NOMEM
; Clobbered: r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_inner_build:
    FN_PROLOGUE 16
    test r8, r8
    jz .inval
    test rsi, rsi
    jz .chk_ct
    test rdi, rdi
    jz .inval

.chk_ct:
    mov r12, rdi            ; content
    mov r13, rsi            ; clen
    mov r14d, edx           ; real_ct
    mov r15, rcx            ; pad_len
    mov rbx, r8             ; out
    mov [rbp], r9           ; out_cap

    ; Validate inner ContentType and content length
    mov edi, r14d
    mov rsi, r13
    call tls_inner_validate_ct
    test rax, rax
    js .done

    ; Check total inner plaintext <= TLS_REC_MAX_INNER_PT (16624)
    ; Guard against u64 overflow on pad_len
    mov rax, TLS_REC_MAX_INNER_PT - 1
    sub rax, r13
    cmp r15, rax
    ja .overflow

    lea rax, [r13 + r15 + 1]
    mov [rbp + 8], rax      ; total_len = clen + 1 + pad_len
    cmp rax, [rbp]          ; total_len <= out_cap ?
    ja .nomem

    ; Copy payload if clen > 0 and content != out
    test r13, r13
    jz .write_ct
    cmp r12, rbx
    je .write_ct
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call aegis_memcpy

.write_ct:
    mov [rbx + r13], r14b

    ; Append zero padding if pad_len > 0
    test r15, r15
    jz .ok
    lea rdi, [rbx + r13 + 1]
    xor esi, esi
    mov rdx, r15
    call aegis_memset

.ok:
    mov rax, [rbp + 8]
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 16
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_inner_build_policy(rdi=ctx, rsi=content, rdx=clen, ecx=real_ct,
;                        r8=out, r9=out_cap) -> rax = inner_len or err
; Purpose  : Compute padding from ctx.pad_policy/pad_param/env_cbs and build
;            TLSInnerPlaintext into out[0..out_cap).
; Inputs   : rdi = const tls_record_ctx* ctx
;            rsi = const uint8_t* content
;            rdx = size_t clen
;            ecx = u8 real_ct
;            r8  = uint8_t* out
;            r9  = size_t out_cap
; Return   : rax = total inner_len or negative error
; Clobbered: r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_inner_build_policy:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval

    mov r12, rsi            ; content
    mov r13, rdx            ; clen
    mov r14d, ecx           ; real_ct
    mov r15, r8             ; out
    mov rbx, r9             ; out_cap

    mov esi, [rdi + tls_record_ctx.pad_policy]
    mov edx, [rdi + tls_record_ctx.pad_param]
    mov rcx, [rdi + tls_record_ctx.env_cbs]
    mov rdi, r13
    lea r8, [rbp]           ; &pad_len
    call tls_inner_calc_pad
    test rax, rax
    js .done

    mov rdi, r12
    mov rsi, r13
    mov edx, r14d
    mov rcx, [rbp]
    mov r8, r15
    mov r9, rbx
    call tls_inner_build
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_inner_parse(rdi=buf, rsi=len, rdx=out_clen, rcx=out_ct, r8=out_pad)
; Purpose  : Parse decrypted TLSInnerPlaintext using SSE2 backward zero-pad
;            scan (16 bytes at a time via pcmpeqb/pmovmskb, then scalar tail).
;            Cleanly handles:
;              (a) zero padding bytes,
;              (b) payload ending in 0x00 (because real_ct != 0 precedes pad),
;              (c) all-zero buffer -> AEGIS_ERR_PROTOCOL without underflow.
; Inputs   : rdi = const uint8_t* buf
;            rsi = size_t len
;            rdx = uint64_t* out_clen (nullable)
;            rcx = uint8_t* out_ct (nullable)
;            r8  = uint64_t* out_pad (nullable)
; Return   : rax = AEGIS_OK (0) on success,
;                  AEGIS_ERR_INVAL if buf == NULL,
;                  AEGIS_ERR_PROTOCOL if len == 0, all-zero, or invalid inner CT,
;                  AEGIS_ERR_RECORD_OVERFLOW if len > TLS_REC_MAX_INNER_PT
; Clobbered: r9, r10, r11, xmm0, xmm1
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_inner_parse:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_proto
    cmp rsi, TLS_REC_MAX_INNER_PT
    ja .err_overflow

    mov r12, rdi            ; buf
    mov r13, rsi            ; len
    mov r14, rdx            ; out_clen
    mov r15, rcx            ; out_ct
    mov rbx, r8             ; out_pad

    ; Cursor r9 = remaining bytes to inspect from the end [0..len]
    mov r9, r13
    pxor xmm0, xmm0

.sse2_loop:
    cmp r9, 16
    jb .scalar_tail
    lea r10, [r12 + r9 - 16]
    movdqu xmm1, [r10]
    pcmpeqb xmm1, xmm0
    pmovmskb eax, xmm1
    cmp eax, 0xFFFF
    jne .found_in_block
    sub r9, 16
    jmp .sse2_loop

.found_in_block:
    ; At least one byte in [r9-16 .. r9-1] is non-zero.
    ; Invert mask so bit i == 1 means byte i is NON-ZERO; bsr finds highest.
    xor eax, 0xFFFF
    bsr ecx, eax            ; ecx in [0..15]
    lea r9, [r9 - 16 + rcx] ; exact index of last non-zero byte
    jmp .have_ct_index

.scalar_tail:
    test r9, r9
    jz .err_proto           ; reached start of buffer without non-zero byte
.scalar_loop:
    dec r9
    movzx eax, byte [r12 + r9]
    test eax, eax
    jnz .have_ct_index
    test r9, r9
    jnz .scalar_loop
    jmp .err_proto          ; all-zero buffer -> unexpected_message

.have_ct_index:
    ; r9 = index of real_content_type byte (0 <= r9 < len)
    ; clen = r9, real_ct = buf[r9], pad_len = len - 1 - r9
    movzx eax, byte [r12 + r9]
    mov r10d, eax           ; real_ct
    mov r11, r13
    dec r11
    sub r11, r9             ; pad_len = len - 1 - r9

    ; Save r9, r10, r11 across call using callee-saved? Wait: r12..r15, rbx used.
    ; Re-use r12 (no longer need buf), r13 (no longer need len)!
    mov r12, r9             ; clen
    mov r13, r11            ; pad_len
    push r10
    sub rsp, 8              ; keep 16-byte stack alignment
    mov edi, r10d
    mov rsi, r12
    call tls_inner_validate_ct
    add rsp, 8
    pop r10
    test rax, rax
    js .done

    ; Write outputs
    test r14, r14
    jz .skip_clen
    mov [r14], r12
.skip_clen:
    test r15, r15
    jz .skip_ct
    mov [r15], r10b
.skip_ct:
    test rbx, rbx
    jz .ok
    mov [rbx], r13
.ok:
    xor eax, eax
.done:
    pxor xmm1, xmm1
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.err_proto:
    pxor xmm1, xmm1
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.err_overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_inner_parse_scalar(rdi=buf, rsi=len, rdx=out_clen, rcx=out_ct, r8=out_pad)
; Purpose  : Pure scalar backward-scan implementation of TLSInnerPlaintext
;            parsing (reference / differential-test counterpart to SSE2 path).
; Inputs   : rdi = const uint8_t* buf
;            rsi = size_t len
;            rdx = uint64_t* out_clen (nullable)
;            rcx = uint8_t* out_ct (nullable)
;            r8  = uint64_t* out_pad (nullable)
; Return   : rax = AEGIS_OK or negative error
; Clobbered: r9, r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_inner_parse_scalar:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_proto
    cmp rsi, TLS_REC_MAX_INNER_PT
    ja .err_overflow

    mov r12, rdi            ; buf
    mov r13, rsi            ; len
    mov r14, rdx            ; out_clen
    mov r15, rcx            ; out_ct
    mov rbx, r8             ; out_pad

    mov r9, r13
.loop:
    test r9, r9
    jz .err_proto
    dec r9
    movzx eax, byte [r12 + r9]
    test eax, eax
    jz .loop

    ; Found real_ct at r9
    mov [rbp], eax          ; real_ct
    mov r10, r13
    dec r10
    sub r10, r9             ; pad_len
    mov [rbp + 8], r10
    mov r12, r9             ; clen

    mov edi, eax
    mov rsi, r12
    call tls_inner_validate_ct
    test rax, rax
    js .done

    test r14, r14
    jz .skip_clen
    mov [r14], r12
.skip_clen:
    test r15, r15
    jz .skip_ct
    mov al, [rbp]
    mov [r15], al
.skip_ct:
    test rbx, rbx
    jz .ok
    mov rax, [rbp + 8]
    mov [rbx], rax
.ok:
    xor eax, eax
.done:
    FN_EPILOGUE 16
.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.err_proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16
.err_overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 16
