; ============================================================================
; tls_record/nonce_seq.asm — RFC 8446 §5.3 Nonce Construction & Seq Counters
; ============================================================================
; Implements:
;   - RFC 8446 §5.3 per-record AEAD nonce:
;       nonce[0..3]  = iv[0..3]
;       nonce[4..11] = iv[4..11] XOR BE64(seq)
;   - Both scalar and SSE2 nonce builders (pure baseline x86-64 + SSE2).
;   - 64-bit per-direction (rx/tx) sequence accounting, strict overflow guard
;     (seq == 0xffffffffffffffff or seq >= seq_limit -> AEGIS_ERR_SEQ_LIMIT),
;     soft rekey threshold tracking, and key-phase state helpers.
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "tls_record.inc"

extern aegis_zeroize

section .text
global tls_nonce_build
global tls_nonce_build_sse2
global tls_nonce_build_from_km
global tls_seq_init
global tls_seq_get
global tls_seq_remaining
global tls_seq_check_available
global tls_seq_advance
global tls_seq_set_limit
global tls_seq_set_soft_limit
global tls_seq_needs_rekey
global tls_seq_mark_exhausted

; ----------------------------------------------------------------------------
; tls_nonce_build(rdi=iv12, rsi=seq, rdx=nonce12_out) -> rax = AEGIS_OK or err
; Purpose  : Construct a 12-byte RFC 8446 §5.3 per-record AEAD nonce:
;            nonce = iv XOR (0x00000000 || BE64(seq)).
;            Safe even if iv12 and nonce12_out alias.
; Inputs   : rdi = const uint8_t* iv12 (12 bytes)
;            rsi = uint64_t seq (host 64-bit unsigned sequence number)
;            rdx = uint8_t* nonce12_out (12 bytes)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rax, rcx, r8
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_nonce_build:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    ; Lower 4 bytes of iv are XORed with 0 -> unchanged
    mov ecx, [rdi + 0]
    ; Upper 8 bytes of iv are XORed with big-endian 64-bit seq
    mov r8, [rdi + 4]
    mov rax, rsi
    bswap rax
    xor r8, rax

    mov [rdx + 0], ecx
    mov [rdx + 4], r8
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_nonce_build_sse2(rdi=iv12, rsi=seq, rdx=nonce12_out) -> rax = AEGIS_OK or err
; Purpose  : SSE2 implementation of RFC 8446 §5.3 nonce construction using
;            baseline SSE2 instructions only (movd, movq, pslldq, pxor).
;            Never reads past the 12-byte iv12 boundary.
; Inputs   : rdi = const uint8_t* iv12 (12 bytes)
;            rsi = uint64_t seq
;            rdx = uint8_t* nonce12_out (12 bytes)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rax, rcx, xmm0, xmm1, xmm2
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_nonce_build_sse2:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    ; Assemble iv12 into xmm0 without reading past offset 12:
    ;   xmm0[0..3]  = iv[0..3]
    ;   xmm0[4..11] = iv[4..11]
    movd xmm0, [rdi + 0]            ; bytes 0..3 in low dword
    movq xmm1, [rdi + 4]            ; bytes 4..11 in low qword
    pslldq xmm1, 4                  ; shift left by 4 bytes -> bytes 4..11
    por xmm0, xmm1                  ; xmm0[0..11] = iv[0..11], [12..15]=0

    ; Build padded big-endian seq in xmm2:
    ;   xmm2[0..3]  = 0
    ;   xmm2[4..11] = BE64(seq)
    mov rax, rsi
    bswap rax
    movq xmm2, rax
    pslldq xmm2, 4

    ; XOR iv and padded BE64(seq)
    pxor xmm0, xmm2

    ; Store exact 12 bytes without writing past nonce12_out + 12
    movd [rdx + 0], xmm0
    psrldq xmm0, 4
    movq [rdx + 4], xmm0

    ; Scrub transient secret-derived vector registers
    pxor xmm0, xmm0
    pxor xmm1, xmm1
    pxor xmm2, xmm2

    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_init(rdi=km, rsi=seq_start, rdx=seq_limit) -> rax = AEGIS_OK or err
; Purpose  : Initialize sequence counter, limit, and bytes_used on an
;            aegis_key_material struct.
; Inputs   : rdi = aegis_key_material* km
;            rsi = uint64_t seq_start (normally 0)
;            rdx = uint64_t seq_limit (0 = unlimited up to 2^64-1)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rax
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_init:
    test rdi, rdi
    jz .inval
    mov [rdi + aegis_key_material.seq], rsi
    mov [rdi + aegis_key_material.seq_limit], rdx
    mov qword [rdi + aegis_key_material.bytes_used], 0
    and dword [rdi + aegis_key_material.flags], ~(TLS_KEY_F_EXHAUSTED | TLS_KEY_F_NEEDS_REKEY)
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_get(rdi=km) -> rax = current seq (or 0 if km==NULL)
; Purpose  : Read current 64-bit record sequence number from aegis_key_material.
; Inputs   : rdi = const aegis_key_material* km
; Return   : rax = uint64_t seq
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_get:
    test rdi, rdi
    jz .null
    mov rax, [rdi + aegis_key_material.seq]
    ret
.null:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; tls_seq_remaining(rdi=km) -> rax = remaining sequence budget
; Purpose  : Return number of records that can still be processed before
;            hitting seq_limit or 0xffffffffffffffff.
; Inputs   : rdi = const aegis_key_material* km
; Return   : rax = remaining record count (0 if exhausted or NULL)
; Clobbered: rcx, rdx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_remaining:
    test rdi, rdi
    jz .zero
    test dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
    jnz .zero

    mov rcx, [rdi + aegis_key_material.seq]
    mov rdx, [rdi + aegis_key_material.seq_limit]
    test rdx, rdx
    jnz .bounded

    ; Unbounded: max usable seq before 0xffffffffffffffff wrap guard is -1
    mov rax, -1
    cmp rcx, rax
    jae .zero
    sub rax, rcx
    ret

.bounded:
    cmp rcx, rdx
    jae .zero
    mov rax, rdx
    sub rax, rcx
    ret

.zero:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; tls_seq_check_available(rdi=km) -> rax = AEGIS_OK or AEGIS_ERR_SEQ_LIMIT
; Purpose  : Verify whether the current sequence number is valid for one more
;            record without advancing it. Rejects seq == 0xffffffffffffffff,
;            explicit exhausted flag, or seq >= seq_limit (when seq_limit != 0).
; Inputs   : rdi = const aegis_key_material* km
; Return   : rax = AEGIS_OK (0), AEGIS_ERR_INVAL, or AEGIS_ERR_SEQ_LIMIT
; Clobbered: rcx, rdx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_check_available:
    test rdi, rdi
    jz .inval

    test dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
    jnz .limit

    mov rcx, [rdi + aegis_key_material.seq]
    cmp rcx, -1                         ; 0xffffffffffffffff guard
    je .limit

    mov rdx, [rdi + aegis_key_material.seq_limit]
    test rdx, rdx
    jz .ok
    cmp rcx, rdx
    jae .limit

.ok:
    xor eax, eax
    ret
.limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_advance(rdi=km) -> rax = new seq or AEGIS_ERR_SEQ_LIMIT
; Purpose  : Atomically check sequence guard and increment km.seq by 1.
;            Marks TLS_KEY_F_EXHAUSTED if the newly reached seq hits limit
;            or 0xffffffffffffffff.
; Inputs   : rdi = aegis_key_material* km
; Return   : rax = previous (used) seq >= 0 if fits in i64, or better:
;            returns AEGIS_OK (0) on success and updates km.seq, or
;            AEGIS_ERR_SEQ_LIMIT if already exhausted!
;            Note: check tls_seq_get before advance to obtain the record seq,
;            or use tls_nonce_build_from_km.
; Clobbered: rcx, rdx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_advance:
    test rdi, rdi
    jz .inval
    test dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
    jnz .limit

    mov rcx, [rdi + aegis_key_material.seq]
    cmp rcx, -1
    je .mark_and_fail

    mov rdx, [rdi + aegis_key_material.seq_limit]
    test rdx, rdx
    jz .inc
    cmp rcx, rdx
    jae .mark_and_fail

.inc:
    inc rcx
    mov [rdi + aegis_key_material.seq], rcx
    cmp rcx, -1
    je .set_exhausted
    test rdx, rdx
    jz .ok
    cmp rcx, rdx
    jb .ok
.set_exhausted:
    or dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
.ok:
    xor eax, eax
    ret

.mark_and_fail:
    or dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
.limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_set_limit(rdi=km, rsi=limit) -> rax = AEGIS_OK or err
; Purpose  : Configure hard per-epoch sequence limit on aegis_key_material.
; Inputs   : rdi = aegis_key_material* km
;            rsi = uint64_t limit (0 = unlimited up to 2^64-1)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_set_limit:
    test rdi, rdi
    jz .inval
    mov [rdi + aegis_key_material.seq_limit], rsi
    and dword [rdi + aegis_key_material.flags], ~TLS_KEY_F_EXHAUSTED
    test rsi, rsi
    jz .chk_max
    mov rcx, [rdi + aegis_key_material.seq]
    cmp rcx, rsi
    jb .ok
    or dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
    jmp .ok
.chk_max:
    mov rcx, [rdi + aegis_key_material.seq]
    cmp rcx, -1
    jne .ok
    or dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_set_soft_limit(rdi=epoch_state, rsi=soft_limit) -> rax = AEGIS_OK or err
; Purpose  : Configure soft sequence warning threshold for proactive KeyUpdate.
; Inputs   : rdi = tls_epoch_state*
;            rsi = uint64_t soft_limit (0 disables soft warning)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_set_soft_limit:
    test rdi, rdi
    jz .inval
    mov [rdi + tls_epoch_state.soft_seq_limit], rsi
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_seq_needs_rekey(rdi=epoch_state) -> rax = 1 if soft/hard limit reached
; Purpose  : Check whether an epoch should initiate KeyUpdate based on
;            soft_seq_limit, hard seq_limit, or exhausted flag.
; Inputs   : rdi = const tls_epoch_state*
; Return   : rax = 1 if rekey recommended/required, 0 otherwise
; Clobbered: rcx, rdx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_needs_rekey:
    xor eax, eax
    test rdi, rdi
    jz .done
    test dword [rdi + tls_epoch_state.active + aegis_key_material.flags], (TLS_KEY_F_EXHAUSTED | TLS_KEY_F_NEEDS_REKEY)
    jnz .yes

    mov rcx, [rdi + tls_epoch_state.active + aegis_key_material.seq]
    cmp rcx, -1
    je .yes

    mov rdx, [rdi + tls_epoch_state.soft_seq_limit]
    test rdx, rdx
    jz .chk_hard
    cmp rcx, rdx
    jae .yes

.chk_hard:
    mov rdx, [rdi + tls_epoch_state.active + aegis_key_material.seq_limit]
    test rdx, rdx
    jz .done
    cmp rcx, rdx
    jae .yes
    ret
.yes:
    mov eax, 1
.done:
    ret

; ----------------------------------------------------------------------------
; tls_seq_mark_exhausted(rdi=km) -> rax = AEGIS_OK or err
; Purpose  : Explicitly mark key material exhausted so no further records use it.
; Inputs   : rdi = aegis_key_material*
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_seq_mark_exhausted:
    test rdi, rdi
    jz .inval
    or dword [rdi + aegis_key_material.flags], TLS_KEY_F_EXHAUSTED
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_nonce_build_from_km(rdi=km, rsi=nonce12_out) -> rax = AEGIS_OK or err
; Purpose  : Validate km sequence limit and construct the 12-byte RFC 8446 §5.3
;            nonce for the current km.seq without incrementing km.seq.
; Inputs   : rdi = const aegis_key_material* km
;            rsi = uint8_t* nonce12_out (12 bytes)
; Return   : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_SEQ_LIMIT
; Clobbered: rcx, rdx, r8
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_nonce_build_from_km:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov r12, rdi
    mov r13, rsi

    call tls_seq_check_available
    test rax, rax
    js .done

    lea rdi, [r12 + aegis_key_material.iv]
    mov rsi, [r12 + aegis_key_material.seq]
    mov rdx, r13
    call tls_nonce_build
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 0
