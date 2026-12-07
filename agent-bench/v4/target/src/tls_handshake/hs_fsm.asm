; ============================================================================
; src/tls_handshake/hs_fsm.asm — Handshake FSM & 4B Streaming Accumulator
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Implements the TLS 1.3 handshake state machine for both client and server,
; supporting:
;   - Multiple handshake messages packed in a single TLS record
;   - Single handshake message fragmented across multiple TLS records
;   - Strict state-transition validation (unexpected_message alert)
;   - Complete server flight generation (SH + EE + Cert + CV + Fin)
;   - Complete client flight processing and Finished emission
;   - Post-handshake KeyUpdate initiation and handling
;
; Public Symbols:
;   tls_hs_init(rdi=ctx*, rsi=cfg*) -> rax = status
;   tls_hs_free(rdi=ctx*) -> rax = status
;   tls_hs_set_alert(rdi=ctx*, esi=level, edx=desc, rcx=err_code) -> rax
;   tls_hs_get_alert(rdi=ctx*, rsi=level*, rdx=desc*) -> rax = pending_flag
;   tls_hs_get_state(rdi=ctx*) -> rax = state
;   tls_hs_is_connected(rdi=ctx*) -> rax = 1 or 0
;   tls_hs_client_start(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
;   tls_hs_feed(rdi=ctx*, rsi=in, rdx=in_len, rcx=out, r8=cap, r9=out_len*)
;   tls_hs_initiate_key_update(rdi=ctx*, esi=req, rdx=out, rcx=cap, r8=len*)
;   tls_hs_close(rdi=ctx*) -> rax = status
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern tls_read_u24_be
extern tls_hs_encode_client_hello
extern tls_hs_decode_client_hello
extern tls_hs_encode_server_hello
extern tls_hs_decode_server_hello
extern tls_hs_encode_encrypted_extensions
extern tls_hs_decode_encrypted_extensions
extern tls_hs_encode_certificate
extern tls_hs_decode_certificate
extern tls_hs_encode_cert_verify
extern tls_hs_decode_cert_verify
extern tls_hs_encode_finished
extern tls_hs_decode_finished
extern tls_hs_transcript_append
extern tls_hs_transcript_hash
extern tls_hs_ks_init_early
extern tls_hs_ks_derive_handshake
extern tls_hs_ks_derive_application
extern tls_hs_ks_derive_resumption
extern tls_hs_key_update_step
extern tls_hs_encode_key_update
extern tls_hs_process_key_update

section .text

global tls_hs_init
global tls_hs_free
global tls_hs_set_alert
global tls_hs_get_alert
global tls_hs_get_state
global tls_hs_is_connected
global tls_hs_client_start
global tls_hs_feed
global tls_hs_initiate_key_update
global tls_hs_close

; ----------------------------------------------------------------------------
; _rng_fill(rdi=ctx*, rsi=out, rdx=len) -> rax = status
; Purpose:   Helper to invoke cfg.env_cbs.rng_fill(rng_ctx, out, len).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = len.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
_rng_fill:
    FN_PROLOGUE 0
    mov r8, [rdi + tls_hs_ctx.cfg + tls_hs_config.env_cbs]
    test r8, r8
    jz .inval
    mov rax, [r8 + aegis_env_cbs.rng_fill]
    test rax, rax
    jz .inval
    mov rdi, [r8 + aegis_env_cbs.rng_ctx]
    ; rsi = out, rdx = len
    call rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _append_current_msg_to_transcript(rdi=ctx*) -> rax = status
; Purpose:   Appends ctx.hdr_buf[4] followed by ctx.msg_buf[cur_msg_len]
;            to ctx.transcript_buf.
; Inputs:    rdi = tls_hs_ctx*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
_append_current_msg_to_transcript:
    FN_PROLOGUE 0
    mov r12, rdi
    lea rsi, [r12 + tls_hs_ctx.hdr_buf]
    mov rdx, TLS_HS_HDR_LEN
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    test edx, edx
    jz .ok
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    call tls_hs_transcript_append
    FN_EPILOGUE 0
.ok:
    xor rax, rax
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_init(rdi=ctx*, rsi=cfg*) -> rax = status
; Purpose:   Validates config, zeroes tls_hs_ctx, copies config, generates
;            ephemeral X25519 keypair, and initializes early_secret.
; Inputs:    rdi = tls_hs_ctx*, rsi = const tls_hs_config*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; cfg

    ; Validate required vtables and role
    mov eax, [r13 + tls_hs_config.role]
    cmp eax, TLS_ROLE_SERVER
    ja .inval
    cmp qword [r13 + tls_hs_config.hash_vt], 0
    je .inval
    cmp qword [r13 + tls_hs_config.kex_vt], 0
    je .inval
    cmp qword [r13 + tls_hs_config.env_cbs], 0
    je .inval

    ; Server requires Ed25519 identity keypair
    cmp eax, TLS_ROLE_SERVER
    jne .zero_ctx
    cmp qword [r13 + tls_hs_config.local_privkey], 0
    je .inval
    cmp qword [r13 + tls_hs_config.local_pubkey], 0
    je .inval

.zero_ctx:
    mov rdi, r12
    xor esi, esi
    mov rdx, TLS_HS_CTX_SIZE
    call aegis_memset

    ; Copy config into ctx.cfg
    lea rdi, [r12 + tls_hs_ctx.cfg]
    mov rsi, r13
    mov rdx, TLS_HS_CONFIG_SIZE
    call aegis_memcpy

    mov dword [r12 + tls_hs_ctx.magic], TLS_HS_CTX_MAGIC
    mov eax, [r13 + tls_hs_config.role]
    mov [r12 + tls_hs_ctx.role], eax
    mov qword [r12 + tls_hs_ctx.transcript_cap], TLS_HS_TRANSCRIPT_CAP

    cmp eax, TLS_ROLE_SERVER
    je .init_server_state
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_START
    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_START
    jmp .gen_x25519

.init_server_state:
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_RECV_CH
    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_RECV_CH
    ; Pre-generate server_random
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.server_random]
    mov rdx, TLS_HS_RANDOM_LEN
    call _rng_fill
    test rax, rax
    js .err_out

.gen_x25519:
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.local_x25519_priv]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call _rng_fill
    test rax, rax
    js .err_out

    mov r14, [r12 + tls_hs_ctx.cfg + tls_hs_config.kex_vt]
    lea rdi, [r12 + tls_hs_ctx.local_x25519_pub]
    lea rsi, [r12 + tls_hs_ctx.local_x25519_priv]
    call [r14 + aegis_kex_vtable.x25519_keygen]
    test rax, rax
    js .err_out

    mov rdi, r12
    call tls_hs_ks_init_early
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_free(rdi=ctx*) -> rax = status
; Purpose:   Zeroizes the entire tls_hs_ctx, wiping all secrets and keys.
; Inputs:    rdi = tls_hs_ctx*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_free:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, TLS_HS_CTX_SIZE
    call aegis_zeroize
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_set_alert(rdi=ctx*, esi=level, edx=desc, rcx=err_code) -> rax = err
; Purpose:   Records a TLS alert on ctx, transitions to TLS_STATE_ERROR,
;            and returns err_code.
; Inputs:    rdi = ctx*, esi = alert level, edx = alert desc, rcx = err_code.
; Return:    rax = err_code.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_set_alert:
    test rdi, rdi
    jz .done
    mov eax, [rdi + tls_hs_ctx.state]
    mov [rdi + tls_hs_ctx.prev_state], eax
    mov dword [rdi + tls_hs_ctx.state], TLS_STATE_ERROR
    mov [rdi + tls_hs_ctx.last_alert_level], sil
    mov [rdi + tls_hs_ctx.last_alert_desc], dl
    mov byte [rdi + tls_hs_ctx.pending_alert_send], 1
    mov [rdi + tls_hs_ctx.last_error], rcx
.done:
    mov rax, rcx
    ret

; ----------------------------------------------------------------------------
; tls_hs_get_alert(rdi=ctx*, rsi=out_level*, rdx=out_desc*) -> rax = pending
; Purpose:   Reads last recorded alert level & description.
; Inputs:    rdi = ctx*, rsi = uint8_t* level, rdx = uint8_t* desc.
; Return:    rax = 1 if pending alert present, 0 otherwise, or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_get_alert:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .skip_lvl
    movzx ecx, byte [rdi + tls_hs_ctx.last_alert_level]
    mov [rsi], cl
.skip_lvl:
    test rdx, rdx
    jz .skip_desc
    movzx ecx, byte [rdi + tls_hs_ctx.last_alert_desc]
    mov [rdx], cl
.skip_desc:
    movzx eax, byte [rdi + tls_hs_ctx.pending_alert_send]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_hs_get_state(rdi=ctx*) -> rax = state
; ----------------------------------------------------------------------------
tls_hs_get_state:
    test rdi, rdi
    jz .inval
    mov eax, [rdi + tls_hs_ctx.state]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_hs_is_connected(rdi=ctx*) -> rax = 1 if CONNECTED else 0
; ----------------------------------------------------------------------------
tls_hs_is_connected:
    test rdi, rdi
    jz .no
    cmp dword [rdi + tls_hs_ctx.state], TLS_STATE_CONNECTED
    jne .no
    mov eax, 1
    ret
.no:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; tls_hs_client_start(rdi=ctx*, rsi=out_buf, rdx=out_cap, rcx=out_len*) -> rax
; Purpose:   Initiates client handshake: generates client_random & optional
;            legacy_session_id, encodes ClientHello, appends to transcript,
;            and transitions START -> WAIT_SH.
; Inputs:    rdi = ctx*, rsi = out_buf, rdx = out_cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_client_start:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi
    mov r13, rsi            ; out_buf
    mov r14, rdx            ; out_cap
    mov r15, rcx            ; out_len*

    cmp dword [r12 + tls_hs_ctx.magic], TLS_HS_CTX_MAGIC
    jne .inval
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_CLIENT
    jne .bad_state
    cmp dword [r12 + tls_hs_ctx.state], TLS_STATE_START
    jne .bad_state

    ; Generate 32-byte client_random
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.client_random]
    mov rdx, TLS_HS_RANDOM_LEN
    call _rng_fill
    test rax, rax
    js .err_out

    ; Generate 32-byte legacy_session_id unless NO_SESSION_ID flag is set
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_NO_SESSION_ID
    jnz .no_sid
    mov qword [r12 + tls_hs_ctx.legacy_session_id_len], TLS_HS_SESSION_ID_MAX
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.legacy_session_id]
    mov rdx, TLS_HS_SESSION_ID_MAX
    call _rng_fill
    test rax, rax
    js .err_out
    jmp .encode_ch

.no_sid:
    mov qword [r12 + tls_hs_ctx.legacy_session_id_len], 0

.encode_ch:
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    call tls_hs_encode_client_hello
    test rax, rax
    js .err_out

    ; Append ClientHello to transcript
    mov rdi, r12
    mov rsi, r13
    mov rdx, [r15]
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_START
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_SH
    xor rax, rax
    FN_EPILOGUE 0

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _server_build_flight(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Builds the complete server handshake flight after ClientHello:
;            ServerHello -> HS keys -> EncryptedExtensions -> Certificate ->
;            CertificateVerify -> Server Finished -> th_server_fin -> APP keys.
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16.
; ----------------------------------------------------------------------------
_server_build_flight:
    FN_PROLOGUE 16
    mov r12, rdi            ; ctx
    mov r13, rsi            ; write_ptr
    mov r14, rsi
    add r14, rdx            ; end_ptr
    mov r15, rcx            ; out_len*
    mov rbx, rsi            ; base_ptr

    ; 1. ServerHello
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_SEND_SH
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    sub rdx, r13
    lea rcx, [rbp]
    call tls_hs_encode_server_hello
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp]
    add r13, rdx
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    ; Derive handshake_secret + hs_read_key + hs_write_key
    mov rdi, r12
    call tls_hs_ks_derive_handshake
    test rax, rax
    js .err_out

    ; 2. EncryptedExtensions
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_SEND_EE
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    sub rdx, r13
    lea rcx, [rbp]
    call tls_hs_encode_encrypted_extensions
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp]
    add r13, rdx
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    ; 3. Certificate
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_SEND_CERT
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    sub rdx, r13
    lea rcx, [rbp]
    call tls_hs_encode_certificate
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp]
    add r13, rdx
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    ; 4. CertificateVerify
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_SEND_CV
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    sub rdx, r13
    lea rcx, [rbp]
    call tls_hs_encode_cert_verify
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp]
    add r13, rdx
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    ; 5. Server Finished (keyed with server_hs_traffic)
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_SEND_FIN
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.server_hs_traffic]
    mov rdx, r13
    mov rcx, r14
    sub rcx, r13
    lea r8, [rbp]
    call tls_hs_encode_finished
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [rbp]
    add r13, rdx
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    ; Snapshot Transcript-Hash(CH..ServerFinished) BEFORE Client Finished!
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.th_server_fin]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Derive application traffic secrets & keys
    mov rdi, r12
    call tls_hs_ks_derive_application
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_SEND_FIN
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_FIN

    sub r13, rbx
    mov [r15], r13
    xor rax, rax
.err_out:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; _hs_dispatch_message(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Validates state transition for ctx.cur_msg_type and dispatches
;            the assembled handshake message in ctx.msg_buf[0..cur_msg_len).
; Inputs:    rdi = ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16.
; ----------------------------------------------------------------------------
_hs_dispatch_message:
    FN_PROLOGUE 16
    mov r12, rdi            ; ctx
    mov r13, rsi            ; out
    mov r14, rdx            ; cap
    mov r15, rcx            ; out_len*
    mov qword [r15], 0

    mov eax, [r12 + tls_hs_ctx.state]
    mov ebx, [r12 + tls_hs_ctx.cur_msg_type]

    ; Check terminal states first
    cmp eax, TLS_STATE_CLOSED
    je .bad_state
    cmp eax, TLS_STATE_ERROR
    je .bad_state

    ; Post-handshake states
    cmp eax, TLS_STATE_CONNECTED
    je .on_connected
    cmp eax, TLS_STATE_KEY_UPDATING
    je .on_connected

    ; Role-specific handshake states
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_SERVER
    je .server_states

    ; ---- Client States ----
    cmp eax, TLS_STATE_WAIT_SH
    je .cli_wait_sh
    cmp eax, TLS_STATE_WAIT_EE
    je .cli_wait_ee
    cmp eax, TLS_STATE_WAIT_CERT
    je .cli_wait_cert
    cmp eax, TLS_STATE_WAIT_CV
    je .cli_wait_cv
    cmp eax, TLS_STATE_WAIT_FIN
    je .cli_wait_fin
    jmp .unexpected_msg

.cli_wait_sh:
    cmp ebx, TLS_HS_SERVER_HELLO
    jne .unexpected_msg
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_server_hello
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov rdi, r12
    call tls_hs_ks_derive_handshake
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_SH
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_EE
    xor rax, rax
    FN_EPILOGUE 16

.cli_wait_ee:
    cmp ebx, TLS_HS_ENCRYPTED_EXTENSIONS
    jne .unexpected_msg
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_encrypted_extensions
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_EE
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_CERT
    xor rax, rax
    FN_EPILOGUE 16

.cli_wait_cert:
    cmp ebx, TLS_HS_CERTIFICATE
    jne .unexpected_msg
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_certificate
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_CERT
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_CV
    xor rax, rax
    FN_EPILOGUE 16

.cli_wait_cv:
    cmp ebx, TLS_HS_CERTIFICATE_VERIFY
    jne .unexpected_msg
    ; Verify BEFORE appending CertificateVerify to transcript!
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_cert_verify
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_CV
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_WAIT_FIN
    xor rax, rax
    FN_EPILOGUE 16

.cli_wait_fin:
    cmp ebx, TLS_HS_FINISHED
    jne .unexpected_msg
    ; Verify Server Finished BEFORE appending it to transcript!
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.server_hs_traffic]
    lea rdx, [r12 + tls_hs_ctx.msg_buf]
    mov ecx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_finished
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    ; Snapshot Transcript-Hash(CH..ServerFinished) BEFORE Client Finished!
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.th_server_fin]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Derive application secrets & keys
    mov rdi, r12
    call tls_hs_ks_derive_application
    test rax, rax
    js .err_out

    ; Emit Client Finished into out_buf (keyed with client_hs_traffic)
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.client_hs_traffic]
    mov rdx, r13
    mov rcx, r14
    mov r8, r15
    call tls_hs_encode_finished
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, [r15]
    call tls_hs_transcript_append
    test rax, rax
    js .err_out

    mov rdi, r12
    call tls_hs_ks_derive_resumption
    test rax, rax
    js .err_out

    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_PEER_VERIFIED
    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_FIN
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_CONNECTED
    xor rax, rax
    FN_EPILOGUE 16

    ; ---- Server States ----
.server_states:
    cmp eax, TLS_STATE_RECV_CH
    je .srv_recv_ch
    cmp eax, TLS_STATE_WAIT_FIN
    je .srv_wait_fin
    jmp .unexpected_msg

.srv_recv_ch:
    cmp ebx, TLS_HS_CLIENT_HELLO
    jne .unexpected_msg
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_client_hello
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    call _server_build_flight
    FN_EPILOGUE 16

.srv_wait_fin:
    cmp ebx, TLS_HS_FINISHED
    jne .unexpected_msg
    ; Verify Client Finished against th_server_fin (transcript before ClientFinished)
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.client_hs_traffic]
    lea rdx, [r12 + tls_hs_ctx.msg_buf]
    mov ecx, [r12 + tls_hs_ctx.cur_msg_len]
    call tls_hs_decode_finished
    test rax, rax
    js .err_out

    mov rdi, r12
    call _append_current_msg_to_transcript
    test rax, rax
    js .err_out

    mov rdi, r12
    call tls_hs_ks_derive_resumption
    test rax, rax
    js .err_out

    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_PEER_VERIFIED
    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_WAIT_FIN
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_CONNECTED
    xor rax, rax
    FN_EPILOGUE 16

    ; ---- Post-Handshake States ----
.on_connected:
    cmp ebx, TLS_HS_KEY_UPDATE
    je .do_key_update
    cmp ebx, TLS_HS_NEW_SESSION_TICKET
    jne .unexpected_msg
    ; Ignore NewSessionTicket on client
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_CLIENT
    jne .unexpected_msg
    xor rax, rax
    FN_EPILOGUE 16

.do_key_update:
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.msg_buf]
    mov edx, [r12 + tls_hs_ctx.cur_msg_len]
    mov rcx, r13
    mov r8, r14
    mov r9, r15
    call tls_hs_process_key_update
    FN_EPILOGUE 16

.unexpected_msg:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_UNEXPECTED_MESSAGE
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
.err_out:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_hs_feed(rdi=ctx*, rsi=in, rdx=in_len, rcx=out, r8=cap, r9=out_len*)
; Purpose:   Streams handshake bytes through the 4-byte header + message
;            accumulator, dispatching each complete handshake message and
;            writing any response flight into out[0..cap).
; Inputs:    rdi = ctx*, rsi = in_ptr, rdx = in_len, rcx = out_buf,
;            r8 = out_cap, r9 = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48 (locals for out_buf, out_cap, out_pos, out_len*).
; ----------------------------------------------------------------------------
tls_hs_feed:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    cmp dword [rdi + tls_hs_ctx.magic], TLS_HS_CTX_MAGIC
    jne .inval
    test rdx, rdx
    jz .empty_in
    test rsi, rsi
    jz .inval

.empty_in:
    mov r12, rdi            ; ctx
    mov r13, rsi            ; in_ptr
    mov r14, rdx            ; in_rem
    mov [rbp + 0], rcx      ; out_buf
    mov [rbp + 8], r8       ; out_cap
    mov [rbp + 16], r9      ; out_len*
    mov qword [rbp + 24], 0 ; out_pos

    test r9, r9
    jz .feed_loop
    mov qword [r9], 0

.feed_loop:
    test r14, r14
    jz .done

    ; Phase 1: Fill 4-byte handshake header
    mov eax, [r12 + tls_hs_ctx.hdr_filled]
    cmp eax, TLS_HS_HDR_LEN
    jae .fill_body

.hdr_byte_loop:
    test r14, r14
    jz .done
    mov eax, [r12 + tls_hs_ctx.hdr_filled]
    cmp eax, TLS_HS_HDR_LEN
    jae .parse_hdr

    mov bl, [r13]
    mov [r12 + tls_hs_ctx.hdr_buf + rax], bl
    inc eax
    mov [r12 + tls_hs_ctx.hdr_filled], eax
    inc r13
    dec r14
    cmp eax, TLS_HS_HDR_LEN
    jb .hdr_byte_loop

.parse_hdr:
    movzx eax, byte [r12 + tls_hs_ctx.hdr_buf]
    mov [r12 + tls_hs_ctx.cur_msg_type], eax

    lea rdi, [r12 + tls_hs_ctx.hdr_buf + 1]
    call tls_read_u24_be
    cmp eax, TLS_HS_MAX_MSG_LEN
    ja .too_large
    mov [r12 + tls_hs_ctx.cur_msg_len], eax
    mov dword [r12 + tls_hs_ctx.msg_filled], 0

    test eax, eax
    jz .dispatch_ready

.fill_body:
    mov eax, [r12 + tls_hs_ctx.cur_msg_len]
    mov ecx, [r12 + tls_hs_ctx.msg_filled]
    sub eax, ecx            ; needed
    jz .dispatch_ready
    test r14, r14
    jz .done

    ; chunk = min(needed, in_rem)
    mov rbx, r14
    cmp rax, rbx
    cmovb rbx, rax

    lea rdi, [r12 + tls_hs_ctx.msg_buf]
    add rdi, rcx
    mov rsi, r13
    mov rdx, rbx
    call aegis_memcpy

    add [r12 + tls_hs_ctx.msg_filled], ebx
    add r13, rbx
    sub r14, rbx

    mov eax, [r12 + tls_hs_ctx.msg_filled]
    cmp eax, [r12 + tls_hs_ctx.cur_msg_len]
    jb .feed_loop

.dispatch_ready:
    mov dword [r12 + tls_hs_ctx.hdr_filled], 0
    mov dword [r12 + tls_hs_ctx.msg_filled], 0

    mov rsi, [rbp + 0]      ; out_buf
    mov rdx, [rbp + 8]      ; out_cap
    mov r8,  [rbp + 24]     ; out_pos
    test rsi, rsi
    jz .dispatch_no_out
    add rsi, r8
    sub rdx, r8
    jmp .do_dispatch
.dispatch_no_out:
    xor edx, edx

.do_dispatch:
    mov qword [rbp + 32], 0 ; msg_out_len
    mov rdi, r12
    lea rcx, [rbp + 32]
    call _hs_dispatch_message
    test rax, rax
    js .err_out

    mov rax, [rbp + 32]
    add [rbp + 24], rax
    jmp .feed_loop

.done:
    mov r9, [rbp + 16]
    test r9, r9
    jz .ret_ok
    mov rax, [rbp + 24]
    mov [r9], rax
.ret_ok:
    xor rax, rax
    FN_EPILOGUE 48

.too_large:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_TOO_LARGE
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_TOO_LARGE
    FN_EPILOGUE 48

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; tls_hs_initiate_key_update(rdi=ctx*, esi=req, rdx=out, rcx=cap, r8=out_len*)
; Purpose:   Encodes an outgoing KeyUpdate(req) message and rotates local
;            app_write_key. If req == 1, sets state = TLS_STATE_KEY_UPDATING.
; Inputs:    rdi = ctx*, esi = 0 or 1, rdx = out, rcx = cap, r8 = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_initiate_key_update:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp dword [rdi + tls_hs_ctx.magic], TLS_HS_CTX_MAGIC
    jne .inval

    mov eax, [rdi + tls_hs_ctx.state]
    cmp eax, TLS_STATE_CONNECTED
    je .state_ok
    cmp eax, TLS_STATE_KEY_UPDATING
    jne .bad_state

.state_ok:
    mov r12, rdi
    mov r13d, esi

    ; Encode KeyUpdate message BEFORE rotating write key (caller encrypts
    ; KeyUpdate under the *old* write key per RFC 8446 §4.6.3!)
    call tls_hs_encode_key_update
    test rax, rax
    js .err_out

    ; Rotate local app_write_key
    mov rdi, r12
    mov esi, 1
    call tls_hs_key_update_step
    test rax, rax
    js .err_out

    cmp r13d, TLS_KEY_UPDATE_REQUESTED
    jne .ret_ok
    mov dword [r12 + tls_hs_ctx.prev_state], TLS_STATE_CONNECTED
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_KEY_UPDATING

.ret_ok:
    xor rax, rax
    FN_EPILOGUE 0

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_close(rdi=ctx*) -> rax = status
; Purpose:   Transitions handshake context to TLS_STATE_CLOSED.
; Inputs:    rdi = tls_hs_ctx*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_close:
    test rdi, rdi
    jz .inval
    mov eax, [rdi + tls_hs_ctx.state]
    mov [rdi + tls_hs_ctx.prev_state], eax
    mov dword [rdi + tls_hs_ctx.state], TLS_STATE_CLOSED
    xor rax, rax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
