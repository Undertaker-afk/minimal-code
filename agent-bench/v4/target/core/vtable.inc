; ============================================================================
; core/vtable.inc — Cross-module function-pointer tables (READ-ONLY)
; ============================================================================
%ifndef AEGIS_CORE_VTABLE_INC
%define AEGIS_CORE_VTABLE_INC

; Crypto Hash VTable (implemented by crypto_hash)
struc aegis_hash_vtable
    .sha256_hash:       resq 1  ; (data, len, out32) -> status
    .sha1_hash:         resq 1  ; (data, len, out20) -> status
    .hmac_sha256:       resq 1  ; (key, klen, data, dlen, out32) -> status
    .hkdf_extract:      resq 1  ; (salt, slen, ikm, ilen, prk32) -> status
    .hkdf_expand_label: resq 1  ; (secret, lbl, llen, ctx, clen, out, olen) -> status
endstruc
%define AEGIS_HASH_VTABLE_SIZE 40

; Crypto AEAD VTable (implemented by crypto_aead)
struc aegis_aead_vtable
    .seal: resq 1               ; (key_mat, nonce12, aad, aad_len, pt, pt_len, ct_out, tag16_out) -> status
    .open: resq 1               ; (key_mat, nonce12, aad, aad_len, ct, ct_len, tag16, pt_out) -> status
endstruc
%define AEGIS_AEAD_VTABLE_SIZE 16

; Crypto KEX VTable (implemented by crypto_kex)
struc aegis_kex_vtable
    .x25519_keygen:     resq 1  ; (pub32_out, priv32) -> status
    .x25519_scalarmult: resq 1  ; (shared32_out, priv32, peer_pub32) -> status
    .ed25519_sign:      resq 1  ; (sig64_out, msg, mlen, sk32, pk32) -> status
    .ed25519_verify:    resq 1  ; (sig64, msg, mlen, pk32) -> status
endstruc
%define AEGIS_KEX_VTABLE_SIZE 32

; Deterministic Environment Callbacks (passed into TLS / Mux contexts)
struc aegis_env_cbs
    .rng_fill:  resq 1          ; (ctx, out_ptr, len) -> status
    .rng_ctx:   resq 1
    .clock_ns:  resq 1          ; (ctx) -> u64 monotonic ns
    .clock_ctx: resq 1
endstruc
%define AEGIS_ENV_CBS_SIZE 32

%endif
