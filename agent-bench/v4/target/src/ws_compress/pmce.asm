; ============================================================================
; src/ws_compress/pmce.asm — RFC 7692 permessage-deflate Framing & Contexts
; ============================================================================
; Implements RFC 7692 WebSocket permessage-deflate:
;   - Negotiated pmce_cfg (client/server_no_context_takeover, window_bits,
;     min_compress_bytes, max_decompressed_size)
;   - Outbound compression: Z_SYNC_FLUSH + strip 0x00 0x00 0xFF 0xFF trailer,
;     fallback to uncompressed (RSV1=0) when < min_compress_bytes or expansion
;   - Inbound decompression: feed message chunks + append 0x00 0x00 0xFF 0xFF
;     trailer, preserving sliding window on context_takeover or resetting on
;     no_context_takeover
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "ws_compress.inc"

extern sys_alloc_pages
extern sys_free_pages
extern aegis_memcpy
extern aegis_memset
extern ws_inflate_init
extern ws_inflate_reset
extern ws_inflate_set_limit
extern ws_inflate_step
extern ws_deflate_init
extern ws_deflate_reset
extern ws_deflate_compress

section .rodata
align 4
ws_pmce_trailer:
    db 0x00, 0x00, 0xFF, 0xFF

section .text
global ws_pmce_cfg_default
global ws_pmce_init
global ws_pmce_destroy
global ws_pmce_compress
global ws_pmce_decompress
global ws_pmce_inflate_begin
global ws_pmce_inflate_chunk
global ws_pmce_inflate_end

; ----------------------------------------------------------------------------
; ws_pmce_cfg_default(rdi=cfg*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Populate pmce_cfg with RFC 7692 default parameters.
; Inputs  : rdi = pmce_cfg*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_pmce_cfg_default:
    test rdi, rdi
    jz .inval
    mov dword [rdi + pmce_cfg.client_no_context_takeover], 0
    mov dword [rdi + pmce_cfg.server_no_context_takeover], 0
    mov dword [rdi + pmce_cfg.client_max_window_bits], WS_DEFLATE_MAX_WINDOW_BITS
    mov dword [rdi + pmce_cfg.server_max_window_bits], WS_DEFLATE_MAX_WINDOW_BITS
    mov dword [rdi + pmce_cfg.min_compress_bytes], WS_DEFAULT_MIN_COMPRESS_BYTES
    mov dword [rdi + pmce_cfg.is_server], 1
    mov qword [rdi + pmce_cfg.max_decompressed_size], WS_DEFAULT_MAX_DECOMP_SIZE
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_pmce_init(rdi=ctx*, rsi=cfg*, rdx=inf_ctx*, rcx=def_ctx*) -> rax = status
; Purpose : Initialize a pmce_ctx, optionally allocating inflate/deflate
;           contexts via sys_alloc_pages if NULL is passed.
; Inputs  : rdi = pmce_ctx*, rsi = pmce_cfg* (NULL => defaults),
;           rdx = ws_inflate_ctx* (or NULL), rcx = ws_deflate_ctx* (or NULL)
; Return  : rax = AEGIS_OK or negative error code
; Clobbers: r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_pmce_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; pmce_ctx*
    mov r13, rsi                ; cfg*
    mov r14, rdx                ; inf_ctx*
    mov r15, rcx                ; def_ctx*

    mov qword [r12 + pmce_ctx.inf], 0
    mov qword [r12 + pmce_ctx.def], 0
    mov qword [r12 + pmce_ctx.flags], 0
    mov qword [r12 + pmce_ctx.pad0], 0

    test r13, r13
    jnz .copy_cfg
    lea rdi, [r12 + pmce_ctx.cfg]
    call ws_pmce_cfg_default
    jmp .cfg_ready

.copy_cfg:
    lea rdi, [r12 + pmce_ctx.cfg]
    mov rsi, r13
    mov rdx, WS_PMCE_CFG_SIZE
    call aegis_memcpy

.cfg_ready:
    ; Allocate inf_ctx if NULL
    test r14, r14
    jnz .have_inf
    mov rdi, WS_INFLATE_CTX_SIZE
    call sys_alloc_pages
    test rax, rax
    jz .nomem
    mov r14, rax
    or qword [r12 + pmce_ctx.flags], WS_PMCE_FLAG_OWN_INF
.have_inf:
    mov [r12 + pmce_ctx.inf], r14

    ; Allocate def_ctx if NULL
    test r15, r15
    jnz .have_def
    mov rdi, WS_DEFLATE_CTX_SIZE
    call sys_alloc_pages
    test rax, rax
    jz .nomem_free_inf
    mov r15, rax
    or qword [r12 + pmce_ctx.flags], WS_PMCE_FLAG_OWN_DEF
.have_def:
    mov [r12 + pmce_ctx.def], r15

    ; Determine inbound & outbound window_bits based on is_server
    cmp dword [r12 + pmce_ctx.cfg + pmce_cfg.is_server], 0
    je .client_wb
    mov esi, [r12 + pmce_ctx.cfg + pmce_cfg.client_max_window_bits] ; inbound
    mov ebx, [r12 + pmce_ctx.cfg + pmce_cfg.server_max_window_bits] ; outbound
    jmp .init_ctxs
.client_wb:
    mov esi, [r12 + pmce_ctx.cfg + pmce_cfg.server_max_window_bits] ; inbound
    mov ebx, [r12 + pmce_ctx.cfg + pmce_cfg.client_max_window_bits] ; outbound

.init_ctxs:
    mov rdi, r14
    call ws_inflate_init
    test rax, rax
    jnz .fail_cleanup

    mov rdi, r14
    mov rsi, [r12 + pmce_ctx.cfg + pmce_cfg.max_decompressed_size]
    call ws_inflate_set_limit
    test rax, rax
    jnz .fail_cleanup

    mov rdi, r15
    mov esi, 6                  ; default compression level
    mov edx, ebx
    call ws_deflate_init
    test rax, rax
    jnz .fail_cleanup

    xor eax, eax
    FN_EPILOGUE 0

.nomem_free_inf:
    mov rax, AEGIS_ERR_NOMEM
.fail_cleanup:
    push rax
    mov rdi, r12
    call ws_pmce_destroy
    pop rax
    FN_EPILOGUE 0

.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_pmce_destroy(rdi=ctx*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose : Free internally allocated inflate/deflate contexts.
; Inputs  : rdi = pmce_ctx*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_pmce_destroy:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, [r12 + pmce_ctx.flags]

    test r13, WS_PMCE_FLAG_OWN_INF
    jz .chk_def
    mov rdi, [r12 + pmce_ctx.inf]
    test rdi, rdi
    jz .chk_def
    mov rsi, WS_INFLATE_CTX_SIZE
    call sys_free_pages
    mov qword [r12 + pmce_ctx.inf], 0

.chk_def:
    test r13, WS_PMCE_FLAG_OWN_DEF
    jz .done
    mov rdi, [r12 + pmce_ctx.def]
    test rdi, rdi
    jz .done
    mov rsi, WS_DEFLATE_CTX_SIZE
    call sys_free_pages
    mov qword [r12 + pmce_ctx.def], 0

.done:
    mov qword [r12 + pmce_ctx.flags], 0
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _pmce_outbound_no_takeover(rdi=ctx*) -> eax = 1 if reset needed, else 0
; ----------------------------------------------------------------------------
_pmce_outbound_no_takeover:
    cmp dword [rdi + pmce_ctx.cfg + pmce_cfg.is_server], 0
    je .client
    mov eax, [rdi + pmce_ctx.cfg + pmce_cfg.server_no_context_takeover]
    ret
.client:
    mov eax, [rdi + pmce_ctx.cfg + pmce_cfg.client_no_context_takeover]
    ret

; ----------------------------------------------------------------------------
; _pmce_inbound_no_takeover(rdi=ctx*) -> eax = 1 if reset needed, else 0
; ----------------------------------------------------------------------------
_pmce_inbound_no_takeover:
    cmp dword [rdi + pmce_ctx.cfg + pmce_cfg.is_server], 0
    je .client
    mov eax, [rdi + pmce_ctx.cfg + pmce_cfg.client_no_context_takeover]
    ret
.client:
    mov eax, [rdi + pmce_ctx.cfg + pmce_cfg.server_no_context_takeover]
    ret

; ----------------------------------------------------------------------------
; ws_pmce_compress(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                  r8=out_cap, r9=out_rsv1*) -> rax = out_len (>=0) or err
; Purpose : Compress an outbound WebSocket message per RFC 7692:
;           - If in_len < min_compress_bytes: skip compression, set *out_rsv1=0
;           - Else compress with WS_SYNC_FLUSH and strip trailing 00 00 FF FF
;           - If compressed_len >= in_len: fallback to raw, set *out_rsv1=0,
;             and reset deflate ctx so window stays synced
;           - Reset deflate ctx after message if outbound no_context_takeover
; Inputs  : rdi = pmce_ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = uint32_t* out_rsv1
; Return  : rax >= 0 (bytes written to out_ptr) or negative AEGIS_ERR_*
; Clobbers: r10, r11
; Stack   : 32 bytes
; ----------------------------------------------------------------------------
ws_pmce_compress:
    FN_PROLOGUE 32              ; [rbp+0]: in_ptr, [rbp+8]: in_len, [rbp+16]: out_ptr, [rbp+24]: out_cap
    test rdi, rdi
    jz .inval
    test r9, r9
    jz .inval
    test rdx, rdx
    jz .in_ok
    test rsi, rsi
    jz .inval
.in_ok:
    test r8, r8
    jz .overflow
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; ctx*
    mov r13, r9                 ; out_rsv1*
    mov [rbp + 0], rsi
    mov [rbp + 8], rdx
    mov [rbp + 16], rcx
    mov [rbp + 24], r8

    ; Check min_compress_bytes threshold
    mov eax, [r12 + pmce_ctx.cfg + pmce_cfg.min_compress_bytes]
    cmp rdx, rax
    jb .emit_raw_no_reset

    ; Compress with WS_SYNC_FLUSH
    mov rdi, [r12 + pmce_ctx.def]
    mov r9d, WS_SYNC_FLUSH
    call ws_deflate_compress
    test rax, rax
    js .fail

    ; Verify and strip trailing 0x00 0x00 0xFF 0xFF
    cmp rax, 4
    jb .proto_err
    mov rcx, [rbp + 16]         ; out_ptr
    cmp dword [rcx + rax - 4], 0xFFFF0000
    jne .proto_err
    sub rax, 4
    mov r14, rax                ; stripped compressed length

    ; Check if expansion occurred (compressed >= original)
    cmp r14, [rbp + 8]
    jae .fallback_raw

    ; Success with RSV1 = 1
    mov dword [r13], 1
    mov rdi, r12
    call _pmce_outbound_no_takeover
    test eax, eax
    jz .ret_len
    mov rdi, [r12 + pmce_ctx.def]
    call ws_deflate_reset
.ret_len:
    mov rax, r14
    FN_EPILOGUE 32

.fallback_raw:
    ; Reset deflate context because peer won't receive this compressed stream
    mov rdi, [r12 + pmce_ctx.def]
    call ws_deflate_reset

.emit_raw_no_reset:
    mov rdx, [rbp + 8]          ; in_len
    cmp rdx, [rbp + 24]         ; out_cap
    ja .overflow
    mov dword [r13], 0
    test rdx, rdx
    jz .raw_done
    mov rdi, [rbp + 16]         ; out_ptr
    mov rsi, [rbp + 0]          ; in_ptr
    call aegis_memcpy
.raw_done:
    mov rax, [rbp + 8]
    FN_EPILOGUE 32

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 32
.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
.fail:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; ws_pmce_inflate_begin(rdi=ctx*) -> rax = AEGIS_OK or err
; Purpose : Prepare pmce_ctx for a new inbound compressed message.
;           Resets total_out=0; if inbound no_context_takeover is active,
;           resets the full inflate window/state as well.
; Inputs  : rdi = pmce_ctx*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_pmce_inflate_begin:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi

    call _pmce_inbound_no_takeover
    test eax, eax
    jnz .full_reset

    ; Context takeover active: keep window & win_pos, reset per-message counter
    mov r13, [r12 + pmce_ctx.inf]
    mov qword [r13 + ws_inflate_ctx.total_out], 0
    mov dword [r13 + ws_inflate_ctx.state], WS_INF_BLOCK_HDR
    jmp .mark_active

.full_reset:
    mov rdi, [r12 + pmce_ctx.inf]
    call ws_inflate_reset
    test rax, rax
    jnz .fail

.mark_active:
    or qword [r12 + pmce_ctx.flags], WS_PMCE_FLAG_IN_ACTIVE
    xor eax, eax
.fail:
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_pmce_inflate_chunk(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                       r8=out_cap, r9=out_written*) -> rax = status
; Purpose : Feed an inbound compressed chunk for the current message.
;           Returns AEGIS_ERR_AGAIN when awaiting more chunks/trailer.
; Inputs  : rdi = pmce_ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = size_t* out_written
; Return  : rax = AEGIS_OK, AEGIS_ERR_AGAIN, AEGIS_ERR_OVERFLOW, or error
; Clobbers: r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_pmce_inflate_chunk:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rdi, [rdi + pmce_ctx.inf]
    call ws_inflate_step
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_pmce_inflate_end(rdi=ctx*, rsi=out_ptr, rdx=out_cap, rcx=out_written*)
; Purpose : Append the RFC 7692 4-byte 0x00 0x00 0xFF 0xFF trailer to finish
;           inflating the current message, then reset if no_context_takeover.
; Inputs  : rdi = pmce_ctx*, rsi = out_ptr, rdx = out_cap,
;           rcx = size_t* out_written
; Return  : rax = AEGIS_OK or negative error code
; Clobbers: r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_pmce_inflate_end:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    mov qword [rcx], 0

    mov r12, rdi                ; pmce_ctx*
    mov r13, rcx                ; out_written*

    mov rdi, [r12 + pmce_ctx.inf]
    mov r8, rdx                 ; out_cap
    mov rcx, rsi                ; out_ptr
    lea rsi, [rel ws_pmce_trailer]
    mov rdx, 4
    mov r9, r13
    call ws_inflate_step
    ; Note: Because trailer is an empty stored block with BFINAL=0,
    ; ws_inflate_step will process the stored block and then return
    ; AEGIS_ERR_AGAIN at WS_INF_BLOCK_HDR! That is expected and means
    ; the message is completely flushed!
    cmp rax, AEGIS_ERR_AGAIN
    je .msg_flushed
    test rax, rax
    jnz .fail

.msg_flushed:
    and qword [r12 + pmce_ctx.flags], ~WS_PMCE_FLAG_IN_ACTIVE
    mov rdi, r12
    call _pmce_inbound_no_takeover
    test eax, eax
    jz .ok
    mov rdi, [r12 + pmce_ctx.inf]
    call ws_inflate_reset
.ok:
    xor eax, eax
.fail:
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_pmce_decompress(rdi=ctx*, rsi=in_ptr, rdx=in_len, rcx=out_ptr,
;                    r8=out_cap, r9=out_written*) -> rax = AEGIS_OK or err
; Purpose : One-shot RFC 7692 message decompression (begin + chunk + trailer).
; Inputs  : rdi = pmce_ctx*, rsi = in_ptr, rdx = in_len, rcx = out_ptr,
;           r8 = out_cap, r9 = size_t* out_written
; Return  : rax = AEGIS_OK or negative error code
; Clobbers: r10, r11
; Stack   : 32 bytes
; ----------------------------------------------------------------------------
ws_pmce_decompress:
    FN_PROLOGUE 32              ; [rbp+0]: tmp_written, [rbp+8]: out_ptr, [rbp+16]: out_cap
    test rdi, rdi
    jz .inval
    test r9, r9
    jz .inval
    mov qword [r9], 0

    mov r12, rdi                ; pmce_ctx*
    mov r13, rsi                ; in_ptr
    mov r14, rdx                ; in_len
    mov [rbp + 8], rcx          ; out_ptr
    mov [rbp + 16], r8          ; out_cap
    mov r15, r9                 ; out_written*

    mov rdi, r12
    call ws_pmce_inflate_begin
    test rax, rax
    jnz .fail

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, [rbp + 8]
    mov r8, [rbp + 16]
    lea r9, [rbp + 0]
    call ws_pmce_inflate_chunk
    mov rbx, [rbp + 0]          ; bytes written from message payload
    mov [r15], rbx
    cmp rax, AEGIS_ERR_AGAIN
    je .feed_trailer
    test rax, rax
    jnz .fail

.feed_trailer:
    mov rdi, r12
    mov rsi, [rbp + 8]
    add rsi, rbx
    mov rdx, [rbp + 16]
    sub rdx, rbx
    lea rcx, [rbp + 0]
    call ws_pmce_inflate_end
    test rax, rax
    jnz .fail

    add rbx, [rbp + 0]
    mov [r15], rbx
    xor eax, eax
.fail:
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
