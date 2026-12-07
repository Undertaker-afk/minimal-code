; ============================================================================
; tls_record/record_wire.asm — TLS 1.3 Wire Record Header & Ring Streaming
; ============================================================================
; Implements RFC 8446 §5.1-5.2 record header parsing/serialization,
; overflow limits (16384 plaintext / 16640 ciphertext), and incremental
; streaming accumulation over core/ringbuf.asm (aegis_ring).
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "tls_record.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_ring_avail_read
extern aegis_ring_avail_write
extern aegis_ring_peek
extern aegis_ring_read
extern aegis_ring_write
extern aegis_ring_consume
extern tls_record_ct_is_valid_wire

section .text
global tls_record_hdr_parse
global tls_record_hdr_write
global tls_record_hdr_validate
global tls_record_hdr_to_wire
global tls_record_acc_init
global tls_record_acc_reset
global tls_record_ring_peek_hdr
global tls_record_ring_has_complete_frame
global tls_record_ring_pull_frame
global tls_record_ring_push_frame
global tls_record_wire_split_copy

; ----------------------------------------------------------------------------
; tls_record_hdr_parse(rdi=buf, rsi=len, rdx=hdr_out) -> rax = 5 or err
; Purpose  : Parse a 5-byte TLS wire record header and enforce RFC 8446 §5.2
;            maximum ciphertext length (16640 bytes).
; Inputs   : rdi = const uint8_t* buf
;            rsi = size_t len
;            rdx = tls_record_hdr* hdr_out
; Return   : rax = 5 (TLS_REC_HDR_BYTES) on success,
;                  AEGIS_ERR_INVAL if null args,
;                  AEGIS_ERR_AGAIN if len < 5,
;                  AEGIS_ERR_PROTOCOL if invalid ContentType or legacy_version,
;                  AEGIS_ERR_RECORD_OVERFLOW if length > TLS_REC_MAX_CIPHERTEXT
; Clobbered: rcx, r8, r9, r10, r11
; Stack    : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
tls_record_hdr_parse:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .err_inval
    test rdx, rdx
    jz .err_inval
    cmp rsi, TLS_REC_HDR_BYTES
    jb .err_again

    mov r12, rdi            ; buf
    mov r13, rdx            ; hdr_out

    ; Extract fields from 5-byte big-endian wire header
    movzx r14d, byte [r12 + 0]          ; content_type
    movzx r15d, word [r12 + 1]
    xchg r15b, r15b                     ; no-op placeholder avoided below
    movzx eax, byte [r12 + 1]
    shl eax, 8
    movzx ecx, byte [r12 + 2]
    or eax, ecx                         ; legacy_ver (host u16)
    mov r15d, eax

    movzx eax, byte [r12 + 3]
    shl eax, 8
    movzx ecx, byte [r12 + 4]
    or eax, ecx                         ; length (host u16)
    mov ebx, eax

    ; Validate ContentType in {20, 21, 22, 23}
    mov edi, r14d
    call tls_record_ct_is_valid_wire
    test eax, eax
    jz .err_proto

    ; Validate legacy_record_version in [0x0300, 0x0303]
    cmp r15d, TLS_VER_SSL30
    jb .err_proto
    cmp r15d, TLS_VER_TLS12
    ja .err_proto

    ; Enforce RFC 8446 §5.2 absolute upper bound (16384 + 256 = 16640)
    cmp ebx, TLS_REC_MAX_CIPHERTEXT
    ja .err_overflow

    ; Populate tls_record_hdr struct
    mov [r13 + tls_record_hdr.content_type], r14b
    mov byte [r13 + tls_record_hdr.pad0], 0
    mov [r13 + tls_record_hdr.legacy_ver], r15w
    mov [r13 + tls_record_hdr.length], bx
    mov dword [r13 + tls_record_hdr.reserved], 0

    ; Copy raw 5 wire bytes for AEAD AAD
    mov eax, [r12]
    mov [r13 + tls_record_hdr.wire_bytes], eax
    mov al, [r12 + 4]
    mov [r13 + tls_record_hdr.wire_bytes + 4], al

    ; Compute header flags
    mov al, TLS_HDR_F_VALID
    cmp r14d, TLS_CT_CHANGE_CIPHER_SPEC
    jne .chk_app
    or al, TLS_HDR_F_CCS
.chk_app:
    cmp r14d, TLS_CT_APPLICATION_DATA
    jne .chk_v10
    or al, TLS_HDR_F_ENCRYPTED
.chk_v10:
    cmp r15d, TLS_VER_TLS10
    jne .store_flags
    or al, TLS_HDR_F_TLS10_LEGACY
.store_flags:
    mov [r13 + tls_record_hdr.flags], al

    mov rax, TLS_REC_HDR_BYTES
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.err_again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.err_proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.err_overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_hdr_write(edi=ct, esi=legacy_ver, edx=length, rcx=out5) -> rax
; Purpose  : Encode a 5-byte TLS record header in network byte order (BE).
;            Enforces RFC 8446 §5.1-5.2 plaintext (16384) and ciphertext
;            (16640) limits based on ContentType.
; Inputs   : edi = u8 content_type (20..23)
;            esi = u16 legacy_ver (0x0300..0x0303)
;            edx = u32 length
;            rcx = uint8_t* out5 (must hold >= 5 bytes)
; Return   : rax = 5 on success,
;                  AEGIS_ERR_INVAL if out5 == NULL or bad version/type,
;                  AEGIS_ERR_RECORD_OVERFLOW if length exceeds RFC limit
; Clobbered: r8, r9
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_hdr_write:
    FN_PROLOGUE 0
    test rcx, rcx
    jz .inval
    mov r12d, edi           ; ct
    mov r13d, esi           ; legacy_ver
    mov r14d, edx           ; length
    mov r15, rcx            ; out5

    mov edi, r12d
    call tls_record_ct_is_valid_wire
    test eax, eax
    jz .inval

    cmp r13d, TLS_VER_SSL30
    jb .inval
    cmp r13d, TLS_VER_TLS12
    ja .inval

    ; Length limit: ApplicationData allows up to 16640 (TLSCiphertext);
    ; plaintext records (Handshake/Alert/CCS) are capped at 16384.
    cmp r12d, TLS_CT_APPLICATION_DATA
    je .chk_ct_len
    cmp r14d, TLS_REC_MAX_PLAINTEXT
    ja .overflow
    jmp .encode
.chk_ct_len:
    cmp r14d, TLS_REC_MAX_CIPHERTEXT
    ja .overflow

.encode:
    mov [r15 + 0], r12b
    mov eax, r13d
    shr eax, 8
    mov [r15 + 1], al
    mov [r15 + 2], r13b
    mov eax, r14d
    shr eax, 8
    mov [r15 + 3], al
    mov [r15 + 4], r14b

    mov rax, TLS_REC_HDR_BYTES
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_hdr_validate(rdi=hdr, esi=is_encrypted, edx=strict_ver) -> rax
; Purpose  : Enforce epoch-specific RFC 8446 §5.1-5.2 rules on a parsed header.
; Inputs   : rdi = const tls_record_hdr* hdr
;            esi = 0 for plaintext epoch 0, non-zero for encrypted epoch >= 1
;            edx = non-zero to require legacy_ver == 0x0303 (except initial HS)
; Return   : rax = AEGIS_OK or negative error code
; Clobbered: rcx, r8, r9
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_hdr_validate:
    test rdi, rdi
    jz .inval
    movzx eax, byte [rdi + tls_record_hdr.flags]
    test al, TLS_HDR_F_VALID
    jz .inval

    movzx ecx, byte [rdi + tls_record_hdr.content_type]
    movzx r8d, word [rdi + tls_record_hdr.legacy_ver]
    movzx r9d, word [rdi + tls_record_hdr.length]

    test esi, esi
    jnz .encrypted

    ; Epoch 0 (plaintext) checks
    cmp r9d, TLS_REC_MAX_PLAINTEXT
    ja .overflow

    ; Plaintext ApplicationData is forbidden before encryption keys are active
    cmp ecx, TLS_CT_APPLICATION_DATA
    je .proto

    ; Zero-length Handshake / Alert / CCS fragments are invalid in RFC 8446 §5.1
    test r9d, r9d
    jz .proto

    ; Strict version check: 0x0303, or 0x0301 for initial ClientHello
    test edx, edx
    jz .ok
    cmp r8d, TLS_VER_TLS12
    je .ok
    cmp ecx, TLS_CT_HANDSHAKE
    jne .proto
    cmp r8d, TLS_VER_TLS10
    je .ok
    jmp .proto

.encrypted:
    ; Encrypted epoch >= 1 checks
    cmp r9d, TLS_REC_MAX_CIPHERTEXT
    ja .overflow

    cmp ecx, TLS_CT_CHANGE_CIPHER_SPEC
    je .check_ccs
    cmp ecx, TLS_CT_ALERT
    je .check_plain_alert
    cmp ecx, TLS_CT_APPLICATION_DATA
    jne .proto

    ; Encrypted TLSCiphertext requires 0x0303 and >= 17 bytes (1B CT + 16B tag)
    test edx, edx
    jz .chk_min_ct
    cmp r8d, TLS_VER_TLS12
    jne .proto
.chk_min_ct:
    cmp r9d, TLS_REC_MIN_CIPHERTEXT
    jb .proto
    jmp .ok

.check_ccs:
    cmp r8d, TLS_VER_TLS12
    jne .proto
    cmp r9d, TLS_REC_CCS_LEN
    jne .proto
    jmp .ok

.check_plain_alert:
    cmp r9d, TLS_REC_ALERT_LEN
    jne .proto

.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; ----------------------------------------------------------------------------
; tls_record_hdr_to_wire(rdi=hdr, rsi=out5) -> rax = 5 or err
; Purpose  : Serialize a tls_record_hdr back to a 5-byte wire header.
; Inputs   : rdi = const tls_record_hdr*
;            rsi = uint8_t* out5
; Return   : rax = 5 or AEGIS_ERR_INVAL / AEGIS_ERR_RECORD_OVERFLOW
; Clobbered: rcx, rdx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_hdr_to_wire:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    movzx eax, byte [rdi + tls_record_hdr.content_type]
    movzx edx, word [rdi + tls_record_hdr.length]
    movzx ecx, word [rdi + tls_record_hdr.legacy_ver]
    mov rdi, rax
    mov r8, rsi
    mov esi, ecx
    mov rcx, r8
    jmp tls_record_hdr_write
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_acc_init(rdi=acc) -> rax = AEGIS_OK or err
; Purpose  : Initialize a tls_stream_acc incremental record accumulator.
; Inputs   : rdi = tls_stream_acc*
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx, rdx, rsi
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_acc_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    xor esi, esi
    mov rdx, TLS_STREAM_ACC_SIZE
    call aegis_memset
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_acc_reset(rdi=acc) -> rax = AEGIS_OK or err
; Purpose  : Reset accumulator state back to TLS_ACC_NEED_HDR while preserving
;            ccs_streak if desired? Wait: resets all fields to clean state.
; Inputs   : rdi = tls_stream_acc*
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx, rdx, rsi
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_acc_reset:
    test rdi, rdi
    jz .inval
    mov dword [rdi + tls_stream_acc.state], TLS_ACC_NEED_HDR
    mov dword [rdi + tls_stream_acc.ccs_streak], 0
    mov qword [rdi + tls_stream_acc.bytes_needed], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_ring_peek_hdr(rdi=ring, rsi=hdr_out) -> rax = 5 or err
; Purpose  : Non-destructively peek and parse the next 5-byte TLS header
;            from an aegis_ring without advancing head.
; Inputs   : rdi = aegis_ring*
;            rsi = tls_record_hdr* hdr_out
; Return   : rax = 5 on success, AEGIS_ERR_AGAIN if <5 bytes, or parse err
; Clobbered: rcx, rdx, r8..r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_record_ring_peek_hdr:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov r12, rdi            ; ring
    mov r13, rsi            ; hdr_out

    call aegis_ring_avail_read
    cmp rax, TLS_REC_HDR_BYTES
    jb .again

    mov rdi, r12
    lea rsi, [rbp]          ; 5-byte temp header buffer
    mov rdx, TLS_REC_HDR_BYTES
    xor rcx, rcx            ; offset = 0
    call aegis_ring_peek
    cmp rax, TLS_REC_HDR_BYTES
    jne .again

    lea rdi, [rbp]
    mov rsi, TLS_REC_HDR_BYTES
    mov rdx, r13
    call tls_record_hdr_parse
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_ring_has_complete_frame(rdi=ring) -> rax = 1, 0, or err
; Purpose  : Check if a full TLS record (5B header + payload) is buffered in ring.
; Inputs   : rdi = aegis_ring*
; Return   : rax = 1 if complete record available,
;                  0 if partial (need more bytes),
;                  <0 if header invalid or record overflow
; Clobbered: rcx, rdx, rsi, r8..r11
; Stack    : 16 bytes local (tls_record_hdr)
; ----------------------------------------------------------------------------
tls_record_ring_has_complete_frame:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    mov r12, rdi
    lea rsi, [rbp]
    call tls_record_ring_peek_hdr
    cmp rax, AEGIS_ERR_AGAIN
    je .partial
    test rax, rax
    js .done                ; propagate protocol/overflow error

    movzx r13d, word [rbp + tls_record_hdr.length]
    add r13, TLS_REC_HDR_BYTES
    mov rdi, r12
    call aegis_ring_avail_read
    cmp rax, r13
    jb .partial
    mov rax, 1
    FN_EPILOGUE 16
.partial:
    xor eax, eax
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_ring_pull_frame(rdi=acc, rsi=ring, rdx=out_buf, rcx=out_cap, r8=hdr_out)
; Purpose  : Incrementally pull one complete TLS wire record from aegis_ring
;            into out_buf, supporting arbitrary split/fragmented writes.
;            Validates the 5-byte header as soon as 5 bytes arrive so oversized
;            headers fail fast with AEGIS_ERR_RECORD_OVERFLOW.
; Inputs   : rdi = tls_stream_acc* acc
;            rsi = aegis_ring* ring
;            rdx = uint8_t* out_buf
;            rcx = size_t out_cap
;            r8  = tls_record_hdr* hdr_out (nullable)
; Return   : rax = total record bytes pulled (5 + payload_len),
;                  AEGIS_ERR_AGAIN if incomplete record,
;                  AEGIS_ERR_RECORD_OVERFLOW / AEGIS_ERR_PROTOCOL on bad hdr,
;                  AEGIS_ERR_NOMEM if out_cap < 5 + payload_len
; Clobbered: r9, r10, r11
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ring_pull_frame:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_inval
    test rdx, rdx
    jz .err_inval

    mov r12, rdi            ; acc
    mov r13, rsi            ; ring
    mov r14, rdx            ; out_buf
    mov r15, rcx            ; out_cap
    mov rbx, r8             ; hdr_out (nullable)

    mov eax, [r12 + tls_stream_acc.state]
    cmp eax, TLS_ACC_ERROR
    je .err_bad_state
    cmp eax, TLS_ACC_NEED_BODY
    je .need_body

    ; State: TLS_ACC_NEED_HDR
    mov rdi, r13
    lea rsi, [r12 + tls_stream_acc.pending_hdr]
    call tls_record_ring_peek_hdr
    cmp rax, AEGIS_ERR_AGAIN
    je .err_again
    test rax, rax
    js .hdr_error

    ; Header parsed cleanly; compute total bytes needed = 5 + length
    movzx eax, word [r12 + tls_stream_acc.pending_hdr + tls_record_hdr.length]
    add rax, TLS_REC_HDR_BYTES
    mov [r12 + tls_stream_acc.bytes_needed], rax
    mov dword [r12 + tls_stream_acc.state], TLS_ACC_NEED_BODY

.need_body:
    mov rdi, r13
    call aegis_ring_avail_read
    mov rcx, [r12 + tls_stream_acc.bytes_needed]
    cmp rax, rcx
    jb .err_again

    ; Full record is present in ring; check caller capacity before consuming
    cmp r15, rcx
    jb .err_nomem

    ; Atomically read full record (header + body) out of ring
    mov rdi, r13
    mov rsi, r14
    mov rdx, rcx
    call aegis_ring_read
    mov rcx, [r12 + tls_stream_acc.bytes_needed]
    cmp rax, rcx
    jne .err_io

    ; Optionally copy parsed header to hdr_out
    test rbx, rbx
    jz .reset_acc
    mov rdi, rbx
    lea rsi, [r12 + tls_stream_acc.pending_hdr]
    mov rdx, TLS_RECORD_HDR_SIZE
    call aegis_memcpy

.reset_acc:
    mov rax, [r12 + tls_stream_acc.bytes_needed]
    mov dword [r12 + tls_stream_acc.state], TLS_ACC_NEED_HDR
    mov qword [r12 + tls_stream_acc.bytes_needed], 0
    FN_EPILOGUE 0

.hdr_error:
    mov dword [r12 + tls_stream_acc.state], TLS_ACC_ERROR
    FN_EPILOGUE 0

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.err_again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.err_nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.err_bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0
.err_io:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_ring_push_frame(rdi=ring, esi=ct, edx=ver, rcx=payload, r8=plen)
; Purpose  : Atomically write a 5-byte TLS record header + payload into ring.
; Inputs   : rdi = aegis_ring* ring
;            esi = u8 content_type
;            edx = u16 legacy_ver
;            rcx = const uint8_t* payload (nullable iff plen == 0)
;            r8  = size_t plen
; Return   : rax = 5 + plen on success,
;                  AEGIS_ERR_INVAL / AEGIS_ERR_RECORD_OVERFLOW / AEGIS_ERR_BACKPRESSURE
; Clobbered: r9, r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_record_ring_push_frame:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test r8, r8
    jz .chk_hdr
    test rcx, rcx
    jz .inval

.chk_hdr:
    mov r12, rdi            ; ring
    mov r13, rcx            ; payload
    mov r14, r8             ; plen

    ; Encode 5B header first (also enforces RFC 8446 length limits)
    mov edi, esi
    mov esi, edx
    mov rdx, r14
    lea rcx, [rbp]
    call tls_record_hdr_write
    test rax, rax
    js .done

    ; Check ring free space for 5 + plen atomically
    mov rdi, r12
    call aegis_ring_avail_write
    lea r15, [r14 + TLS_REC_HDR_BYTES]
    cmp rax, r15
    jb .backpressure

    ; Write 5-byte header
    mov rdi, r12
    lea rsi, [rbp]
    mov rdx, TLS_REC_HDR_BYTES
    call aegis_ring_write
    cmp rax, TLS_REC_HDR_BYTES
    jne .io_err

    ; Write payload if plen > 0
    test r14, r14
    jz .ok
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call aegis_ring_write
    cmp rax, r14
    jne .io_err

.ok:
    mov rax, r15
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.backpressure:
    mov rax, AEGIS_ERR_BACKPRESSURE
    FN_EPILOGUE 16
.io_err:
    mov rax, AEGIS_ERR_IO
.done:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_wire_split_copy(rdi=src, rsi=len, rdx=chunk_sz, rcx=ring) -> rax
; Purpose  : Feed src[0..len) into ring in bounded chunk_sz pieces (useful for
;            fragmented streaming callers and deterministic split-record tests).
; Inputs   : rdi = const uint8_t* src
;            rsi = size_t len
;            rdx = size_t chunk_sz (if 0, uses len)
;            rcx = aegis_ring* ring
; Return   : rax = total bytes written or negative error
; Clobbered: r8..r11
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_wire_split_copy:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    test rsi, rsi
    jz .zero

    mov r12, rdi            ; src
    mov r13, rsi            ; remaining
    mov r14, rdx            ; chunk_sz
    test r14, r14
    jnz .have_chunk
    mov r14, r13
.have_chunk:
    mov r15, rcx            ; ring
    xor ebx, ebx            ; total_written = 0

.loop:
    test r13, r13
    jz .done
    mov rdx, r14
    cmp rdx, r13
    cmova rdx, r13          ; n = min(chunk_sz, remaining)
    mov rdi, r15
    mov rsi, r12
    call aegis_ring_write
    test rax, rax
    js .done
    jz .done                ; ring full -> return bytes written so far
    add r12, rax
    sub r13, rax
    add rbx, rax
    jmp .loop

.done:
    mov rax, rbx
    FN_EPILOGUE 0
.zero:
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
