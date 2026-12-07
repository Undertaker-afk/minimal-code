; ============================================================================
; src/server_mux/auth_acl.asm — Bearer / query-string HMAC session auth & ACL
; ============================================================================
; Token format (ASCII, `payload "." sig_hex`):
;     payload  = key=value (";" key=value)*
;                sub=<subject up to 32 bytes>   caller identity
;                exp=<decimal seconds>          REQUIRED expiry (monotonic clock)
;                acl=<decimal bitmask>          MUX_ACL_* bits granted
;                room=<name>                    optional room scope (FNV-1a)
;     sig_hex  = 64 hex digits of HMAC-SHA256(ctx.hmac_key, payload)
;
; Tokens arrive either as `Authorization: Bearer <token>` or as a
; `?token=<token>` query-string parameter. The HMAC primitive is injected via
; ctx.hash_vtable.hmac_sha256 (key, klen, data, dlen, out32) so this file has
; no link-time dependency on crypto_hash. Signature comparison is constant
; time (aegis_consttime_eq). Expiry is judged against ctx.env_cbs.clock_ns.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_now_ns
extern mux_session_lookup
extern mux_fnv1a_hash
extern aegis_memset
extern aegis_memcpy
extern aegis_consttime_eq
extern aegis_zeroize

%define MUX_AUTH_SIG_HEX_LEN        64
%define MUX_AUTH_MAX_EXP_SECS       18446744073     ; floor(2^64 / 1e9)

section .rodata
_k_sub:     db "sub"
_k_exp:     db "exp"
_k_acl:     db "acl"
_k_room:    db "room"
_lit_authz: db "authorization:"
_lit_bearer: db "bearer"
_lit_token: db "token="

section .text
global mux_auth_extract_token
global mux_auth_verify
global mux_auth_authorize_conn
global mux_acl_check

; ----------------------------------------------------------------------------
; _match_ci(rdi=p, rsi=remaining, rdx=lit (lowercase), rcx=lit_len)
;          -> rax = 1 if the next lit_len bytes match case-insensitively
; Clobbers: rax, rcx, rdx, rsi, r8, r9, r10
; ----------------------------------------------------------------------------
_match_ci:
    cmp rsi, rcx
    jb .no
    xor r8d, r8d
.loop:
    cmp r8, rcx
    jae .yes
    movzx eax, byte [rdi + r8]
    cmp al, 'A'
    jb .cmp
    cmp al, 'Z'
    ja .cmp
    add al, 32
.cmp:
    mov r9b, [rdx + r8]
    cmp al, r9b
    jne .no
    inc r8
    jmp .loop
.yes:
    mov eax, 1
    ret
.no:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; _is_tok_end(al) -> ZF=1 if the byte terminates a token
; ----------------------------------------------------------------------------
%macro IS_TOK_END 0
    cmp al, ' '
    je %%end
    cmp al, 9
    je %%end
    cmp al, 13
    je %%end
    cmp al, 10
    je %%end
    cmp al, '&'
    je %%end
    test al, al
%%end:
%endmacro

; ----------------------------------------------------------------------------
; mux_auth_extract_token(rdi=src, rsi=len, rdx=kind, rcx=out_slice*)
;                       -> rax = AEGIS_OK or AEGIS_ERR_AUTH / AEGIS_ERR_INVAL
; Purpose : Locate the token inside an Authorization header value
;           (kind 0: "[Authorization:] Bearer <token>", scheme is
;           case-insensitive) or a query string (kind 1: "a=b&token=<tok>").
; Inputs  : rdi = bytes, rsi = length, rdx = 0 header / 1 query,
;           rcx = aegis_slice* receiving {ptr,len} of the token (no copy)
; Return  : AEGIS_OK, AEGIS_ERR_AUTH (no / empty token), AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_auth_extract_token:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval
    mov r12, rdi                ; base
    lea r13, [rdi + rsi]        ; end
    mov r14, rcx                ; out slice
    mov r15, rdi                ; cursor
    cmp rdx, 1
    je .query
    ja .inval

    ; ---- Authorization header value -------------------------------------
    call .skip_ws
    mov rdi, r15
    mov rsi, r13
    sub rsi, r15
    lea rdx, [rel _lit_authz]
    mov ecx, 14
    call _match_ci
    test rax, rax
    jz .scheme
    add r15, 14
    call .skip_ws
.scheme:
    mov rdi, r15
    mov rsi, r13
    sub rsi, r15
    lea rdx, [rel _lit_bearer]
    mov ecx, 6
    call _match_ci
    test rax, rax
    jz .auth
    add r15, 6
    cmp r15, r13
    jae .auth
    mov al, [r15]
    cmp al, ' '
    je .after_scheme
    cmp al, 9
    jne .auth
.after_scheme:
    call .skip_ws
    jmp .take

    ; ---- query string ------------------------------------------------------
.query:
    cmp r12, r13
    jae .auth
    mov r15, r12
    cmp byte [r15], '?'
    jne .q_scan
    inc r15
.q_scan:
    cmp r15, r13
    jae .auth
    mov rdi, r15
    mov rsi, r13
    sub rsi, r15
    lea rdx, [rel _lit_token]
    mov ecx, 6
    call _match_ci
    test rax, rax
    jnz .q_found
.q_next:
    cmp r15, r13
    jae .auth
    cmp byte [r15], '&'
    je .q_amp
    inc r15
    jmp .q_next
.q_amp:
    inc r15
    jmp .q_scan
.q_found:
    add r15, 6

    ; ---- token body: up to whitespace / '&' / NUL / end ---------------------
.take:
    mov rbx, r15                ; token start
.scan:
    cmp r15, r13
    jae .scanned
    mov al, [r15]
    IS_TOK_END
    je .scanned
    inc r15
    jmp .scan
.scanned:
    cmp r15, rbx
    je .auth
    mov [r14 + aegis_slice.ptr], rbx
    mov rax, r15
    sub rax, rbx
    mov [r14 + aegis_slice.len], rax
    xor eax, eax
    FN_EPILOGUE 0

.skip_ws:
    cmp r15, r13
    jae .ws_done
    mov al, [r15]
    cmp al, ' '
    je .ws_adv
    cmp al, 9
    jne .ws_done
.ws_adv:
    inc r15
    jmp .skip_ws
.ws_done:
    ret

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.auth:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _hex_decode(rdi=src, rsi=n_chars (even), rdx=dst) -> rax = 0 ok, -1 bad
; Clobbers: rax, rcx, rsi, r8, r9, r10
; ----------------------------------------------------------------------------
_hex_decode:
    xor r8d, r8d
.loop:
    cmp r8, rsi
    jae .ok
    movzx eax, byte [rdi + r8]
    call .nibble
    js .bad
    mov r10d, eax
    shl r10d, 4
    movzx eax, byte [rdi + r8 + 1]
    call .nibble
    js .bad
    or eax, r10d
    mov rcx, r8
    shr rcx, 1
    mov [rdx + rcx], al
    add r8, 2
    jmp .loop
.ok:
    xor eax, eax
    ret
.bad:
    mov rax, -1
    ret
.nibble:
    cmp al, '0'
    jb .nb_bad
    cmp al, '9'
    jbe .nb_digit
    or al, 0x20
    cmp al, 'a'
    jb .nb_bad
    cmp al, 'f'
    ja .nb_bad
    sub al, 'a' - 10
    movzx eax, al
    test eax, eax               ; clears SF (value 10..15)
    ret
.nb_digit:
    sub al, '0'
    movzx eax, al
    test eax, eax
    ret
.nb_bad:
    mov eax, -1
    test eax, eax               ; SF=1
    ret

; ----------------------------------------------------------------------------
; _parse_u64(rdi=p, rsi=len) -> rax = value, rdx = 0 ok / 1 error
; Clobbers: rax, rcx, rdx, rsi, rdi, r8
; ----------------------------------------------------------------------------
_parse_u64:
    test rsi, rsi
    jz .bad
    cmp rsi, 20
    ja .bad
    xor eax, eax
    mov r8, rdi
.loop:
    movzx ecx, byte [r8]
    sub ecx, '0'
    cmp ecx, 9
    ja .bad
    mov rdx, 10
    mul rdx
    jc .bad
    add rax, rcx
    jc .bad
    inc r8
    dec rsi
    jnz .loop
    xor edx, edx
    ret
.bad:
    xor eax, eax
    mov edx, 1
    ret

; ----------------------------------------------------------------------------
; _key_is(rdi=key, rsi=key_len, rdx=lit, rcx=lit_len) -> rax = 1 if equal
; Clobbers: rax, rcx, rdx, rsi, rdi, r8
; ----------------------------------------------------------------------------
_key_is:
    cmp rsi, rcx
    jne .no
    xor r8d, r8d
.loop:
    cmp r8, rcx
    jae .yes
    mov al, [rdi + r8]
    cmp al, [rdx + r8]
    jne .no
    inc r8
    jmp .loop
.yes:
    mov eax, 1
    ret
.no:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; _auth_parse_claims(rdi=payload, rsi=len, rdx=claims*) -> rax = 0 / AUTH
; Purpose : Split `k=v;k=v` payload and fill mux_auth_claims. Unknown keys
;           are ignored; malformed numbers, oversized subjects, and exp values
;           that would overflow u64 nanoseconds are rejected.
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
_auth_parse_claims:
    FN_PROLOGUE 0
    mov r12, rdi                ; cursor
    lea r13, [rdi + rsi]        ; end
    mov r14, rdx                ; claims*
.seg:
    cmp r12, r13
    jae .done
    ; r15 = end of segment (';' or end)
    mov r15, r12
.find_semi:
    cmp r15, r13
    jae .have_seg
    cmp byte [r15], ';'
    je .have_seg
    inc r15
    jmp .find_semi
.have_seg:
    ; rbx = '=' position inside segment (or segment end if absent)
    mov rbx, r12
.find_eq:
    cmp rbx, r15
    jae .no_eq
    cmp byte [rbx], '='
    je .have_eq
    inc rbx
    jmp .find_eq
.no_eq:
    jmp .next_seg
.have_eq:
    ; key = [r12, rbx), val = [rbx+1, r15)
    mov rdi, r12
    mov rsi, rbx
    sub rsi, r12
    lea rdx, [rel _k_sub]
    mov ecx, 3
    call _key_is
    test rax, rax
    jnz .do_sub
    mov rdi, r12
    mov rsi, rbx
    sub rsi, r12
    lea rdx, [rel _k_exp]
    mov ecx, 3
    call _key_is
    test rax, rax
    jnz .do_exp
    mov rdi, r12
    mov rsi, rbx
    sub rsi, r12
    lea rdx, [rel _k_acl]
    mov ecx, 3
    call _key_is
    test rax, rax
    jnz .do_acl
    mov rdi, r12
    mov rsi, rbx
    sub rsi, r12
    lea rdx, [rel _k_room]
    mov ecx, 4
    call _key_is
    test rax, rax
    jnz .do_room
    jmp .next_seg

.do_sub:
    mov rdx, r15
    lea rsi, [rbx + 1]
    sub rdx, rsi                ; value length
    cmp rdx, MUX_MAX_SUBJECT_LEN
    ja .auth
    test rdx, rdx
    jz .auth
    mov [r14 + mux_auth_claims.sub_len], edx
    lea rdi, [r14 + mux_auth_claims.subject]
    call aegis_memcpy
    or dword [r14 + mux_auth_claims.flags], MUX_CLAIM_F_HAS_SUB
    jmp .next_seg

.do_exp:
    lea rdi, [rbx + 1]
    mov rsi, r15
    sub rsi, rdi
    call _parse_u64
    test rdx, rdx
    jnz .auth
    mov rcx, MUX_AUTH_MAX_EXP_SECS
    cmp rax, rcx
    ja .auth
    mov rcx, MUX_NS_PER_SEC
    mul rcx
    mov [r14 + mux_auth_claims.exp_ns], rax
    or dword [r14 + mux_auth_claims.flags], MUX_CLAIM_F_HAS_EXP
    jmp .next_seg

.do_acl:
    lea rdi, [rbx + 1]
    mov rsi, r15
    sub rsi, rdi
    call _parse_u64
    test rdx, rdx
    jnz .auth
    and eax, MUX_ACL_ALL
    mov [r14 + mux_auth_claims.acl_mask], eax
    or dword [r14 + mux_auth_claims.flags], MUX_CLAIM_F_HAS_ACL
    jmp .next_seg

.do_room:
    lea rdi, [rbx + 1]
    mov rsi, r15
    sub rsi, rdi
    jz .auth
    cmp rsi, MUX_MAX_ROOM_NAME
    ja .auth
    call mux_fnv1a_hash
    mov [r14 + mux_auth_claims.room_hash], rax
    or dword [r14 + mux_auth_claims.flags], MUX_CLAIM_F_HAS_ROOM

.next_seg:
    lea r12, [r15 + 1]
    jmp .seg
.done:
    xor eax, eax
    FN_EPILOGUE 0
.auth:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_auth_verify(rdi=ctx*, rsi=token, rdx=token_len, rcx=claims_out*)
;                -> rax = AEGIS_OK or AEGIS_ERR_AUTH / AEGIS_ERR_INVAL
; Purpose : Verify `payload.sig_hex`: split at the last '.', recompute
;           HMAC-SHA256 over the payload with ctx.hmac_key, compare in
;           constant time, parse claims, and reject tokens whose exp is at or
;           before the injected clock. Increments stats.auth_failures on any
;           rejection of a well-formed request.
; Inputs  : rdi = mux_ctx* (needs hash_vtable.hmac_sha256 + hmac key),
;           rsi = token bytes, rdx = length, rcx = mux_auth_claims* (64 B)
; Return  : AEGIS_OK, AEGIS_ERR_AUTH (forged / expired / malformed),
;           AEGIS_ERR_INVAL (bad ctx / missing key or hash primitive)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 64 bytes (FN_PROLOGUE 64): [0..31]=computed MAC [32..63]=sig
; ----------------------------------------------------------------------------
mux_auth_verify:
    FN_PROLOGUE 64
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    mov r12, rdi                ; ctx
    mov r13, rsi                ; token
    mov r14, rdx                ; token len
    mov r15, rcx                ; claims out

    mov rax, [r12 + mux_ctx.hash_vtable]
    test rax, rax
    jz .inval
    cmp qword [rax + aegis_hash_vtable.hmac_sha256], 0
    je .inval
    cmp qword [r12 + mux_ctx.hmac_key_ptr], 0
    je .inval
    cmp qword [r12 + mux_ctx.hmac_key_len], 0
    je .inval

    mov rdi, r15
    xor esi, esi
    mov edx, MUX_AUTH_CLAIMS_SIZE
    call aegis_memset

    ; Locate the last '.'
    mov rbx, r14
.dot:
    test rbx, rbx
    jz .fail
    dec rbx
    cmp byte [r13 + rbx], '.'
    jne .dot
    ; rbx = payload length, signature = token[rbx+1 ..]
    test rbx, rbx
    jz .fail
    mov rax, r14
    sub rax, rbx
    dec rax
    cmp rax, MUX_AUTH_SIG_HEX_LEN
    jne .fail

    lea rdi, [r13 + rbx + 1]
    mov esi, MUX_AUTH_SIG_HEX_LEN
    lea rdx, [rbp + 32]
    call _hex_decode
    test rax, rax
    jnz .fail

    mov rax, [r12 + mux_ctx.hash_vtable]
    mov r10, [rax + aegis_hash_vtable.hmac_sha256]
    mov rdi, [r12 + mux_ctx.hmac_key_ptr]
    mov rsi, [r12 + mux_ctx.hmac_key_len]
    mov rdx, r13
    mov rcx, rbx
    lea r8, [rbp + 0]
    call r10
    test rax, rax
    js .fail

    lea rdi, [rbp + 0]
    lea rsi, [rbp + 32]
    mov edx, 32
    call aegis_consttime_eq
    mov r14, rax                ; 1 = signature matches
    lea rdi, [rbp + 0]
    mov esi, 64
    call aegis_zeroize
    cmp r14, 1
    jne .fail

    mov rdi, r13
    mov rsi, rbx
    mov rdx, r15
    call _auth_parse_claims
    test rax, rax
    jnz .fail
    test dword [r15 + mux_auth_claims.flags], MUX_CLAIM_F_HAS_EXP
    jz .fail

    mov rdi, r12
    call mux_now_ns
    cmp rax, [r15 + mux_auth_claims.exp_ns]
    jae .fail                   ; now >= exp -> expired

    xor eax, eax
    FN_EPILOGUE 64
.fail:
    inc qword [r12 + mux_ctx.stats + mux_stats.auth_failures]
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 64
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; mux_auth_authorize_conn(rdi=ctx*, rsi=conn_id, rdx=token, rcx=token_len)
;                        -> rax = AEGIS_OK or negative AEGIS_ERR_*
; Purpose : Verify a token and bind its claims to a live session: ACL mask
;           (default READ|SUBSCRIBE when the token carries none), expiry,
;           subject, optional room scope; sets MUX_CONN_F_AUTHENTICATED.
; Return  : AEGIS_OK, NOT_FOUND, AUTH, INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 64 bytes (FN_PROLOGUE 64): mux_auth_claims
; ----------------------------------------------------------------------------
mux_auth_authorize_conn:
    FN_PROLOGUE 64
    mov r12, rdi
    mov r13, rdx
    mov r14, rcx
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r15, rax                ; conn*

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    lea rcx, [rbp + 0]
    call mux_auth_verify
    test rax, rax
    jnz .ret

    mov eax, MUX_ACL_READ | MUX_ACL_SUBSCRIBE
    test dword [rbp + mux_auth_claims.flags], MUX_CLAIM_F_HAS_ACL
    jz .set_acl
    mov eax, [rbp + mux_auth_claims.acl_mask]
.set_acl:
    mov [r15 + mux_conn.acl_mask], eax
    mov rax, [rbp + mux_auth_claims.exp_ns]
    mov [r15 + mux_conn.auth_exp_ns], rax
    mov qword [r15 + mux_conn.reserved], 0
    test dword [rbp + mux_auth_claims.flags], MUX_CLAIM_F_HAS_ROOM
    jz .subject
    mov rax, [rbp + mux_auth_claims.room_hash]
    mov [r15 + mux_conn.reserved], rax
.subject:
    lea rdi, [r15 + mux_conn.auth_subject]
    xor esi, esi
    mov edx, MUX_MAX_SUBJECT_LEN
    call aegis_memset
    mov edx, [rbp + mux_auth_claims.sub_len]
    mov [r15 + mux_conn.auth_sub_len], dx
    test edx, edx
    jz .flags
    lea rdi, [r15 + mux_conn.auth_subject]
    lea rsi, [rbp + mux_auth_claims.subject]
    call aegis_memcpy
.flags:
    or dword [r15 + mux_conn.flags], MUX_CONN_F_AUTHENTICATED
    xor eax, eax
.ret:
    FN_EPILOGUE 64
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; mux_acl_check(rdi=ctx*, rsi=conn_id, edx=required_mask, rcx=room* or 0)
;              -> rax = AEGIS_OK, AEGIS_ERR_AUTH, or AEGIS_ERR_NOT_FOUND
; Purpose : Decide whether a connection may perform an action: its token must
;           not have expired, it must hold every bit in required_mask, and for
;           a room target it must also satisfy room.acl_required and any room
;           scope embedded in its token.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_acl_check:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, edx
    mov r14, rcx
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r15, rax

    test dword [r15 + mux_conn.flags], MUX_CONN_F_AUTHENTICATED
    jz .mask
    mov rbx, [r15 + mux_conn.auth_exp_ns]
    test rbx, rbx
    jz .mask
    mov rdi, r12
    call mux_now_ns
    cmp rax, rbx
    jae .deny
.mask:
    mov ecx, [r15 + mux_conn.acl_mask]
    not ecx
    test r13d, ecx
    jnz .deny
    test r14, r14
    jz .ok
    mov eax, [r14 + mux_room.acl_required]
    test eax, ecx
    jnz .deny
    mov rax, [r15 + mux_conn.reserved]
    test rax, rax
    jz .ok
    cmp rax, [r14 + mux_room.name_hash]
    jne .deny
.ok:
    xor eax, eax
    FN_EPILOGUE 0
.deny:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
