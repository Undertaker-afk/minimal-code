; ============================================================================
; http_upgrade/http_negotiate.asm — Subprotocol & permessage-deflate Negotiation
; ============================================================================
; Implements:
;   - ws_negotiate_subprotocol
;   - ws_negotiate_extensions
;   - ws_upgrade_handshake
;
; RFC 6455 §4.2.2 & RFC 7692 §7 Compliance:
;   - Server-ordered preference matching for Sec-WebSocket-Protocol.
;   - Strict permessage-deflate parameter parsing (client_no_context_takeover,
;     server_no_context_takeover, client_max_window_bits[=8..15],
;     server_max_window_bits=8..15), rejecting unknown/malformed/duplicate
;     parameters and falling back cleanly to subsequent comma-separated offers.
;   - Full ws_upgrade_handshake orchestrator producing ws_negotiated.
; ============================================================================
default rel

%include "http_upgrade.inc"

section .rodata
_hdr_ws_proto:      db "Sec-WebSocket-Protocol", 0
_hdr_ws_ext:        db "Sec-WebSocket-Extensions", 0

_ext_pm_deflate:    db "permessage-deflate", 0
%define _EXT_PM_DEFLATE_LEN 18

_param_snc:         db "server_no_context_takeover", 0
%define _PARAM_SNC_LEN 26
_param_cnc:         db "client_no_context_takeover", 0
%define _PARAM_CNC_LEN 26
_param_swbits:      db "server_max_window_bits", 0
%define _PARAM_SWBITS_LEN 22
_param_cwbits:      db "client_max_window_bits", 0
%define _PARAM_CWBITS_LEN 22

_semi_snc:          db "; server_no_context_takeover", 0
%define _SEMI_SNC_LEN 28
_semi_cnc:          db "; client_no_context_takeover", 0
%define _SEMI_CNC_LEN 28
_semi_swbits:       db "; server_max_window_bits=", 0
%define _SEMI_SWBITS_LEN 25
_semi_cwbits:       db "; client_max_window_bits=", 0
%define _SEMI_CWBITS_LEN 25

section .text
global ws_negotiate_subprotocol
global ws_negotiate_extensions
global ws_upgrade_handshake

; ============================================================================
; ws_negotiate_subprotocol(rdi=req*, rsi=cfg*, rdx=neg*) -> rax = AEGIS_OK/err
; ----------------------------------------------------------------------------
; Purpose : Match client Sec-WebSocket-Protocol offers against server's
;           ordered preference list (exact case-sensitive token match).
; Inputs  : rdi = http_req_view* req
;           rsi = ws_upgrade_cfg* cfg (may be NULL)
;           rdx = ws_negotiated* neg
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm1.
; Stack   : FN_PROLOGUE 48 (cursor [rbp+0], tok [rbp+8..23], idx [rbp+24..39]).
; ============================================================================
ws_negotiate_subprotocol:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov qword [rdx + ws_negotiated.subprotocol_ptr], 0
    mov qword [rdx + ws_negotiated.subprotocol_len], 0

    cmp qword [rdi + http_req_view.ws_proto_idx], HTTP_HDR_NONE
    je .ok
    test rsi, rsi
    jz .ok
    mov rcx, [rsi + ws_upgrade_cfg.subprotocols_cnt]
    test rcx, rcx
    jz .ok
    mov r8, [rsi + ws_upgrade_cfg.subprotocols_ptr]
    test r8, r8
    jz .ok

    mov r12, rdi                ; req*
    mov r13, rsi                ; cfg*
    mov r14, rdx                ; neg*
    xor r15, r15                ; pref_idx = 0

.pref_loop:
    cmp r15, [r13 + ws_upgrade_cfg.subprotocols_cnt]
    jae .ok

    mov rax, [r13 + ws_upgrade_cfg.subprotocols_ptr]
    imul rcx, r15, AEGIS_SLICE_SIZE
    mov r8, [rax + rcx + aegis_slice.ptr]
    mov r9, [rax + rcx + aegis_slice.len]
    mov [rbp + 24], r8          ; pref_ptr
    mov [rbp + 32], r9          ; pref_len

    xor rbx, rbx                ; hdr_start_idx = 0
.hdr_loop:
    mov rdi, r12
    lea rsi, [rel _hdr_ws_proto]
    mov rdx, 22
    mov rcx, rbx
    call http_hdr_find_next
    test rax, rax
    js .next_pref

    mov rbx, rax
    imul r10, rax, HTTP_HDR_ENTRY_SIZE
    add r10, [r12 + http_req_view.hdrs_ptr]
    mov qword [rbp + 0], 0      ; token cursor = 0
    mov [rbp + 40], r10         ; save entry*

.tok_loop:
    mov r10, [rbp + 40]
    mov rdi, [r10 + http_hdr_entry.val_ptr]
    mov rsi, [r10 + http_hdr_entry.val_len]
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 8]
    call http_token_list_iter
    cmp rax, 1
    jne .next_hdr

    mov rdi, [rbp + 8 + aegis_slice.ptr]
    mov rsi, [rbp + 8 + aegis_slice.len]
    mov rdx, [rbp + 24]
    mov rcx, [rbp + 32]
    call http_slice_eq
    test rax, rax
    jz .tok_loop

    ; Matched!
    mov r8, [rbp + 24]
    mov r9, [rbp + 32]
    mov [r14 + ws_negotiated.subprotocol_ptr], r8
    mov [r14 + ws_negotiated.subprotocol_len], r9
    jmp .ok

.next_hdr:
    inc rbx
    jmp .hdr_loop

.next_pref:
    inc r15
    jmp .pref_loop

.ok:
    xor rax, rax
    FN_EPILOGUE 48
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 48

; ============================================================================
; _neg_parse_wbits(rdi=ptr, rsi=len) -> rax = 8..15 or -1
; Parses optional quoted or unquoted decimal integer in [8, 15].
; ============================================================================
_neg_parse_wbits:
    test rsi, rsi
    jz .bad
    ; Strip optional surrounding double quotes
    cmp rsi, 2
    jb .no_quotes
    cmp byte [rdi], '"'
    jne .no_quotes
    cmp byte [rdi + rsi - 1], '"'
    jne .no_quotes
    inc rdi
    sub rsi, 2
    test rsi, rsi
    jz .bad
.no_quotes:
    cmp rsi, 1
    je .one_digit
    cmp rsi, 2
    je .two_digits
    jmp .bad
.one_digit:
    movzx eax, byte [rdi]
    sub eax, '0'
    cmp eax, 8
    jb .bad
    cmp eax, 9
    ja .bad
    ret
.two_digits:
    cmp byte [rdi], '1'
    jne .bad
    movzx eax, byte [rdi + 1]
    sub eax, '0'
    cmp eax, 5
    ja .bad
    add eax, 10
    ret
.bad:
    mov rax, -1
    ret

; ============================================================================
; _neg_append_bytes(rdi=dst_buf, rsi=u64* pos, rdx=cap, rcx=src, r8=src_len)
; Appends src[0..src_len] into dst_buf if *pos + src_len <= cap.
; Returns rax = 0 on success, -1 on overflow.
; ============================================================================
_neg_append_bytes:
    mov rax, [rsi]
    add rax, r8
    cmp rax, rdx
    ja .ovf
    push rsi
    push rcx
    push r8
    mov r9, [rsi]
    lea rdi, [rdi + r9]
    mov rsi, rcx
    mov rdx, r8
    call aegis_memcpy
    pop r8
    pop rcx
    pop rsi
    add [rsi], r8
    xor rax, rax
    ret
.ovf:
    mov rax, -1
    ret

; ============================================================================
; _neg_append_wbits(rdi=dst_buf, rsi=u64* pos, rdx=cap, rcx=wbits_8_to_15)
; Appends 1 or 2 ASCII digits for wbits (8..15).
; ============================================================================
_neg_append_wbits:
    mov rax, [rsi]
    cmp rcx, 10
    jae .two
    inc rax
    cmp rax, rdx
    ja .ovf
    add cl, '0'
    mov r8, [rsi]
    mov [rdi + r8], cl
    inc qword [rsi]
    xor rax, rax
    ret
.two:
    add rax, 2
    cmp rax, rdx
    ja .ovf
    mov r8, [rsi]
    mov byte [rdi + r8], '1'
    sub cl, 10
    add cl, '0'
    mov [rdi + r8 + 1], cl
    add qword [rsi], 2
    xor rax, rax
    ret
.ovf:
    mov rax, -1
    ret

; ============================================================================
; _neg_try_deflate_offer(rdi=offer_ptr, rsi=offer_len, rdx=cfg*, rcx=neg*)
; ----------------------------------------------------------------------------
; Parses one comma-delimited extension offer. If it is a valid
; permessage-deflate offer compatible with cfg, populates neg and returns 1.
; Otherwise returns 0 so caller can fall back to the next offer.
; Stack locals (96B):
;   [rbp+0]  : offer_snc     [rbp+8]  : seen_snc
;   [rbp+16] : offer_cnc     [rbp+24] : seen_cnc
;   [rbp+32] : offer_swbits  [rbp+40] : seen_swbits
;   [rbp+48] : offer_cwbits  [rbp+56] : seen_cwbits
;   [rbp+64] : cur_pos       [rbp+72] : out_pos (for formatting)
; ============================================================================
_neg_try_deflate_offer:
    FN_PROLOGUE 96
    mov r12, rdi                ; offer_ptr
    mov r13, rsi                ; offer_len
    mov r14, rdx                ; cfg*
    mov r15, rcx                ; neg*

    ; Zero local offer state
    mov rdi, rbp
    xor rsi, rsi
    mov rdx, 80
    call aegis_memset

    ; Find first ';' or end of offer -> extension name
    xor rbx, rbx
.find_semi0:
    cmp rbx, r13
    jae .name_end0
    cmp byte [r12 + rbx], ';'
    je .name_end0
    inc rbx
    jmp .find_semi0
.name_end0:
    mov rdi, r12
    mov rsi, rbx
    call http_trim_ows          ; rax = name_ptr, rdx = name_len
    mov rdi, rax
    mov rsi, rdx
    lea rdx, [rel _ext_pm_deflate]
    mov rcx, _EXT_PM_DEFLATE_LEN
    call http_slice_eq
    test rax, rax
    jz .reject_offer

    ; Advance past ';' if present
    cmp rbx, r13
    jae .params_done
    inc rbx                     ; skip ';'

.param_loop:
    cmp rbx, r13
    jae .params_done

    mov r8, rbx                 ; param_start
.find_semi_p:
    cmp rbx, r13
    jae .param_end
    cmp byte [r12 + rbx], ';'
    je .got_semi_p
    inc rbx
    jmp .find_semi_p
.got_semi_p:
    mov r9, rbx
    inc rbx                     ; advance past ';'
    jmp .trim_param
.param_end:
    mov r9, rbx

.trim_param:
    lea rdi, [r12 + r8]
    mov rsi, r9
    sub rsi, r8
    call http_trim_ows          ; rax = p_ptr, rdx = p_len
    test rdx, rdx
    jz .reject_offer            ; empty parameter after ';' is malformed

    ; Search for '=' in parameter
    xor rcx, rcx
.find_eq:
    cmp rcx, rdx
    jae .no_eq
    cmp byte [rax + rcx], '='
    je .has_eq
    inc rcx
    jmp .find_eq

.no_eq:
    ; Parameter without '=':
    ;   client_no_context_takeover / server_no_context_takeover / client_max_window_bits
    mov [rbp + 64], rax         ; save p_ptr
    mov [rbp + 72], rdx         ; save p_len

    mov rdi, rax
    mov rsi, rdx
    lea rdx, [rel _param_cnc]
    mov rcx, _PARAM_CNC_LEN
    call http_slice_eq
    test rax, rax
    jz .chk_noeq_snc
    cmp qword [rbp + 24], 0     ; seen_cnc?
    jne .reject_offer
    mov qword [rbp + 24], 1
    mov qword [rbp + 16], 1
    jmp .param_loop

.chk_noeq_snc:
    mov rdi, [rbp + 64]
    mov rsi, [rbp + 72]
    lea rdx, [rel _param_snc]
    mov rcx, _PARAM_SNC_LEN
    call http_slice_eq
    test rax, rax
    jz .chk_noeq_cwbits
    cmp qword [rbp + 8], 0      ; seen_snc?
    jne .reject_offer
    mov qword [rbp + 8], 1
    mov qword [rbp + 0], 1
    jmp .param_loop

.chk_noeq_cwbits:
    mov rdi, [rbp + 64]
    mov rsi, [rbp + 72]
    lea rdx, [rel _param_cwbits]
    mov rcx, _PARAM_CWBITS_LEN
    call http_slice_eq
    test rax, rax
    jz .reject_offer            ; unknown param or server_max_window_bits without '='
    cmp qword [rbp + 56], 0     ; seen_cwbits?
    jne .reject_offer
    mov qword [rbp + 56], 1
    mov qword [rbp + 48], WS_DEFLATE_DEFAULT_WBITS
    jmp .param_loop

.has_eq:
    ; Split at '=': pname = [rax .. rcx], pval = [rax+rcx+1 .. rdx]
    mov [rbp + 64], rax         ; p_ptr
    mov [rbp + 72], rcx         ; pname_len
    lea r8, [rax + rcx + 1]     ; pval_ptr
    mov r9, rdx
    sub r9, rcx
    dec r9                      ; pval_len
    mov [rbp + 80], r8
    mov [rbp + 88], r9

    ; Check server_max_window_bits
    mov rdi, rax
    mov rsi, rcx
    lea rdx, [rel _param_swbits]
    mov rcx, _PARAM_SWBITS_LEN
    call http_slice_eq
    test rax, rax
    jz .chk_eq_cwbits
    cmp qword [rbp + 40], 0     ; seen_swbits?
    jne .reject_offer
    mov rdi, [rbp + 80]
    mov rsi, [rbp + 88]
    call _neg_parse_wbits
    test rax, rax
    js .reject_offer
    mov qword [rbp + 40], 1
    mov [rbp + 32], rax
    jmp .param_loop

.chk_eq_cwbits:
    mov rdi, [rbp + 64]
    mov rsi, [rbp + 72]
    lea rdx, [rel _param_cwbits]
    mov rcx, _PARAM_CWBITS_LEN
    call http_slice_eq
    test rax, rax
    jz .reject_offer            ; unknown parameter
    cmp qword [rbp + 56], 0     ; seen_cwbits?
    jne .reject_offer
    mov rdi, [rbp + 80]
    mov rsi, [rbp + 88]
    call _neg_parse_wbits
    test rax, rax
    js .reject_offer
    mov qword [rbp + 56], 1
    mov [rbp + 48], rax
    jmp .param_loop

.params_done:
    ; Combine offer with server cfg
    mov r8, [rbp + 0]           ; final_snc = offer_snc
    mov r9, [rbp + 16]          ; final_cnc = offer_cnc
    mov r10, WS_DEFLATE_DEFAULT_WBITS
    cmp qword [rbp + 40], 0
    je .chk_cfg_merge
    mov r10, [rbp + 32]         ; offer_swbits
.chk_cfg_merge:
    mov r11, WS_DEFLATE_DEFAULT_WBITS
    cmp qword [rbp + 56], 0
    je .chk_cfg_vals
    mov r11, [rbp + 48]         ; offer_cwbits

.chk_cfg_vals:
    test r14, r14
    jz .commit_neg

    or r8, [r14 + ws_upgrade_cfg.server_no_context_takeover]
    or r9, [r14 + ws_upgrade_cfg.client_no_context_takeover]

    mov rax, [r14 + ws_upgrade_cfg.server_max_window_bits]
    cmp rax, WS_DEFLATE_MIN_WBITS
    jb .cfg_cw
    cmp rax, WS_DEFLATE_MAX_WBITS
    ja .cfg_cw
    cmp rax, r10
    cmovb r10, rax              ; final_sw = min(offer_sw, cfg_sw)

.cfg_cw:
    mov rax, [r14 + ws_upgrade_cfg.client_max_window_bits]
    cmp rax, WS_DEFLATE_MIN_WBITS
    jb .commit_neg
    cmp rax, WS_DEFLATE_MAX_WBITS
    ja .commit_neg
    cmp rax, WS_DEFLATE_MAX_WBITS
    je .commit_neg
    ; Server wants client_max_window_bits < 15: client must have offered it
    cmp qword [rbp + 56], 0
    je .reject_offer
    cmp rax, r11
    cmovb r11, rax

.commit_neg:
    mov qword [r15 + ws_negotiated.deflate_enabled], 1
    xor eax, eax
    test r8, r8
    setnz al
    mov [r15 + ws_negotiated.server_no_ctx_takeover], rax
    xor eax, eax
    test r9, r9
    setnz al
    mov [r15 + ws_negotiated.client_no_ctx_takeover], rax
    mov rax, [rbp + 56]
    mov [r15 + ws_negotiated.client_max_wbits_offered], rax

    ; Store server_max_wbits (0 if 15, else 8..14)
    xor eax, eax
    cmp r10, WS_DEFLATE_MAX_WBITS
    cmovb rax, r10
    mov [r15 + ws_negotiated.server_max_wbits], rax

    ; Store client_max_wbits (0 if not offered, else 8..15)
    xor eax, eax
    cmp qword [rbp + 56], 0
    cmovne rax, r11
    mov [r15 + ws_negotiated.client_max_wbits], rax

    ; Format ext_header_buf: "permessage-deflate..."
    mov qword [rbp + 72], 0     ; out_pos = 0
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    lea rcx, [rel _ext_pm_deflate]
    mov r8, _EXT_PM_DEFLATE_LEN
    call _neg_append_bytes

    cmp qword [r15 + ws_negotiated.server_no_ctx_takeover], 0
    je .fmt_cnc
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    lea rcx, [rel _semi_snc]
    mov r8, _SEMI_SNC_LEN
    call _neg_append_bytes

.fmt_cnc:
    cmp qword [r15 + ws_negotiated.client_no_ctx_takeover], 0
    je .fmt_sw
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    lea rcx, [rel _semi_cnc]
    mov r8, _SEMI_CNC_LEN
    call _neg_append_bytes

.fmt_sw:
    mov rcx, [r15 + ws_negotiated.server_max_wbits]
    test rcx, rcx
    jz .fmt_cw
    push rcx
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    lea rcx, [rel _semi_swbits]
    mov r8, _SEMI_SWBITS_LEN
    call _neg_append_bytes
    pop rcx
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    call _neg_append_wbits

.fmt_cw:
    cmp qword [r15 + ws_negotiated.client_max_wbits_offered], 0
    je .fmt_done
    mov rcx, [r15 + ws_negotiated.client_max_wbits]
    cmp rcx, WS_DEFLATE_MAX_WBITS
    jae .fmt_done
    push rcx
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    lea rcx, [rel _semi_cwbits]
    mov r8, _SEMI_CWBITS_LEN
    call _neg_append_bytes
    pop rcx
    lea rdi, [r15 + ws_negotiated.ext_header_buf]
    lea rsi, [rbp + 72]
    mov rdx, HTTP_EXT_BUF_CAP
    call _neg_append_wbits

.fmt_done:
    mov rax, [rbp + 72]
    mov [r15 + ws_negotiated.ext_header_len], rax
    mov rax, 1
    FN_EPILOGUE 96

.reject_offer:
    xor rax, rax
    FN_EPILOGUE 96

; ============================================================================
; ws_negotiate_extensions(rdi=req*, rsi=cfg*, rdx=neg*) -> rax = AEGIS_OK/err
; ----------------------------------------------------------------------------
; Purpose : Negotiate RFC 7692 permessage-deflate from Sec-WebSocket-Extensions.
; Inputs  : rdi = http_req_view* req
;           rsi = ws_upgrade_cfg* cfg (may be NULL)
;           rdx = ws_negotiated* neg
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 32 (cursor [rbp+0], offer [rbp+8..23], entry* [rbp+24]).
; ============================================================================
ws_negotiate_extensions:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov qword [rdx + ws_negotiated.deflate_enabled], 0
    mov qword [rdx + ws_negotiated.server_no_ctx_takeover], 0
    mov qword [rdx + ws_negotiated.client_no_ctx_takeover], 0
    mov qword [rdx + ws_negotiated.server_max_wbits], 0
    mov qword [rdx + ws_negotiated.client_max_wbits], 0
    mov qword [rdx + ws_negotiated.client_max_wbits_offered], 0
    mov qword [rdx + ws_negotiated.ext_header_len], 0

    test rsi, rsi
    jz .chk_present
    cmp qword [rsi + ws_upgrade_cfg.allow_deflate], 0
    je .ok

.chk_present:
    cmp qword [rdi + http_req_view.ws_ext_idx], HTTP_HDR_NONE
    je .ok

    mov r12, rdi                ; req*
    mov r13, rsi                ; cfg*
    mov r14, rdx                ; neg*
    xor rbx, rbx                ; hdr_start_idx = 0

.hdr_loop:
    mov rdi, r12
    lea rsi, [rel _hdr_ws_ext]
    mov rdx, 24
    mov rcx, rbx
    call http_hdr_find_next
    test rax, rax
    js .ok

    mov rbx, rax
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov [rbp + 24], r8
    mov qword [rbp + 0], 0      ; offer cursor = 0

.offer_loop:
    mov r8, [rbp + 24]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 8]
    call http_token_list_iter
    cmp rax, 1
    jne .next_hdr

    mov rdi, [rbp + 8 + aegis_slice.ptr]
    mov rsi, [rbp + 8 + aegis_slice.len]
    mov rdx, r13
    mov rcx, r14
    call _neg_try_deflate_offer
    test rax, rax
    jz .offer_loop              ; fall back cleanly to next offer

.ok:
    xor rax, rax
    FN_EPILOGUE 32
.next_hdr:
    inc rbx
    jmp .hdr_loop
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32

; ============================================================================
; ws_upgrade_handshake(rdi=req*, rsi=cfg*, rdx=neg*) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
; Purpose : Run complete WebSocket upgrade validation, Sec-WebSocket-Accept
;           computation, subprotocol & permessage-deflate negotiation.
; Inputs  : rdi = http_req_view* req (parsed via http_req_parse)
;           rsi = ws_upgrade_cfg* cfg (optional, may be NULL)
;           rdx = ws_negotiated* neg (output struct, 256 bytes)
; Return  : rax = AEGIS_OK (0) on 101 Switching Protocols, else < 0 with
;           neg.status_code (400/401/403/404/405/426/431) and neg.rej_reason.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
ws_upgrade_handshake:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi                ; req*
    mov r13, rsi                ; cfg*
    mov r14, rdx                ; neg*

    mov rdi, r14
    xor rsi, rsi
    mov rdx, WS_NEGOTIATED_SIZE
    call aegis_memset

    cmp qword [r12 + http_req_view.state], HTTP_PARSE_DONE
    jne .req_not_done

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call http_validate_upgrade_headers
    test rax, rax
    js .done

    ; Compute Sec-WebSocket-Accept using cfg.hash_vtable (or fallback SHA-1)
    mov rax, [r12 + http_req_view.ws_key_idx]
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    lea rdx, [r14 + ws_negotiated.accept_key]
    xor rcx, rcx
    test r13, r13
    jz .call_accept
    mov rcx, [r13 + ws_upgrade_cfg.hash_vtable]
.call_accept:
    call ws_compute_accept_key_vtable
    test rax, rax
    js .done
    mov [r14 + ws_negotiated.accept_len], rax

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call ws_negotiate_subprotocol
    test rax, rax
    js .done

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call ws_negotiate_extensions
    test rax, rax
    js .done

    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_SWITCHING_PROTOCOLS
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_NONE
    xor rax, rax
.done:
    FN_EPILOGUE 0

.req_not_done:
    mov rax, [r12 + http_req_view.http_status_hint]
    test rax, rax
    jnz .have_hint
    mov rax, HTTP_STATUS_BAD_REQUEST
.have_hint:
    mov [r14 + ws_negotiated.status_code], rax
    mov rax, [r12 + http_req_view.rej_reason]
    mov [r14 + ws_negotiated.rej_reason], rax
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
