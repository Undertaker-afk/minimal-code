; ============================================================================
; src/tls_handshake/tls_handshake.inc — TLS 1.3 Handshake Constants & Structs
; ============================================================================
; Defines all RFC 8446 protocol constants, cipher suites, handshake message
; types, extensions, alerts, state machine values, and ABI-facing structs:
;   - tls_hs_config
;   - tls_ext_view
;   - tls_hs_ctx
;
; Standalone dependency contract:
;   Depends ONLY on target/core/ (abi.inc, types.inc, errors.inc, vtable.inc).
;   Cryptographic primitives are invoked strictly through vtable pointers in
;   tls_hs_config (aegis_hash_vtable, aegis_kex_vtable, aegis_aead_vtable,
;   and aegis_env_cbs).
; ============================================================================
%ifndef AEGIS_TLS_HANDSHAKE_INC
%define AEGIS_TLS_HANDSHAKE_INC

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; TLS Protocol Versions & Cipher Suites (RFC 8446)
; ----------------------------------------------------------------------------
%define TLS_VERSION_1_0                 0x0301
%define TLS_VERSION_1_2                 0x0303
%define TLS_VERSION_1_3                 0x0304

%define TLS_CS_AES_128_GCM_SHA256       0x1301
%define TLS_CS_CHACHA20_POLY1305_SHA256 0x1303

; ----------------------------------------------------------------------------
; Handshake Message Types (RFC 8446 §4)
; ----------------------------------------------------------------------------
%define TLS_HS_CLIENT_HELLO             1
%define TLS_HS_SERVER_HELLO             2
%define TLS_HS_NEW_SESSION_TICKET       4
%define TLS_HS_END_OF_EARLY_DATA        5
%define TLS_HS_ENCRYPTED_EXTENSIONS     8
%define TLS_HS_CERTIFICATE              11
%define TLS_HS_CERTIFICATE_REQUEST      13
%define TLS_HS_CERTIFICATE_VERIFY       15
%define TLS_HS_FINISHED                 20
%define TLS_HS_KEY_UPDATE               24
%define TLS_HS_MESSAGE_HASH             254

%define TLS_HS_HDR_LEN                  4
%define TLS_HS_MAX_MSG_LEN              8192
%define TLS_HS_TRANSCRIPT_CAP           8192
%define TLS_HS_SNI_MAX_LEN              255
%define TLS_HS_HASH_LEN                 32
%define TLS_HS_RANDOM_LEN               32
%define TLS_HS_SESSION_ID_MAX           32
%define TLS_HS_X25519_KEY_LEN           32
%define TLS_HS_ED25519_KEY_LEN          32
%define TLS_HS_ED25519_SIG_LEN          64
%define TLS_HS_CV_INPUT_LEN             130

; ----------------------------------------------------------------------------
; TLS Extension Types & Parameters (RFC 8446 §4.2, RFC 6066, RFC 7301)
; ----------------------------------------------------------------------------
%define TLS_EXT_SERVER_NAME             0x0000
%define TLS_EXT_SUPPORTED_GROUPS        0x000a
%define TLS_EXT_SIGNATURE_ALGORITHMS    0x000d
%define TLS_EXT_ALPN                    0x0010
%define TLS_EXT_SUPPORTED_VERSIONS      0x002b
%define TLS_EXT_KEY_SHARE               0x0033

; Extension presence bitmask in tls_ext_view.present_mask
%define TLS_EXT_BIT_SNI                 (1 << 0)
%define TLS_EXT_BIT_SUPPORTED_GROUPS    (1 << 1)
%define TLS_EXT_BIT_SIG_ALGS            (1 << 2)
%define TLS_EXT_BIT_ALPN                (1 << 3)
%define TLS_EXT_BIT_SUPPORTED_VERSIONS  (1 << 4)
%define TLS_EXT_BIT_KEY_SHARE           (1 << 5)

; Named groups & signature schemes
%define TLS_GROUP_X25519                0x001d
%define TLS_SIG_ED25519                 0x0807

; ServerName type
%define TLS_SNI_HOST_NAME               0

; ALPN protocol identifiers & bitmasks
%define TLS_ALPN_NONE                   0
%define TLS_ALPN_HTTP_1_1               1
%define TLS_ALPN_AEGIS_WS               2

%define TLS_ALPN_MASK_HTTP_1_1          (1 << 0)
%define TLS_ALPN_MASK_AEGIS_WS          (1 << 1)
%define TLS_ALPN_MASK_BOTH              (TLS_ALPN_MASK_HTTP_1_1 | TLS_ALPN_MASK_AEGIS_WS)

; ----------------------------------------------------------------------------
; KeyUpdate Request Values (RFC 8446 §4.6.3)
; ----------------------------------------------------------------------------
%define TLS_KEY_UPDATE_NOT_REQUESTED    0
%define TLS_KEY_UPDATE_REQUESTED        1

; Key installation callback directions
%define TLS_KEY_DIR_HS_READ             0
%define TLS_KEY_DIR_HS_WRITE            1
%define TLS_KEY_DIR_APP_READ            2
%define TLS_KEY_DIR_APP_WRITE           3

; ----------------------------------------------------------------------------
; TLS Alerts (RFC 8446 §6)
; ----------------------------------------------------------------------------
%define TLS_ALERT_LEVEL_WARNING         1
%define TLS_ALERT_LEVEL_FATAL           2

%define TLS_ALERT_CLOSE_NOTIFY          0
%define TLS_ALERT_UNEXPECTED_MESSAGE    10
%define TLS_ALERT_BAD_RECORD_MAC        20
%define TLS_ALERT_RECORD_OVERFLOW       22
%define TLS_ALERT_HANDSHAKE_FAILURE     40
%define TLS_ALERT_BAD_CERTIFICATE       42
%define TLS_ALERT_ILLEGAL_PARAMETER     47
%define TLS_ALERT_DECODE_ERROR          50
%define TLS_ALERT_DECRYPT_ERROR         51
%define TLS_ALERT_PROTOCOL_VERSION      70
%define TLS_ALERT_INTERNAL_ERROR        80
%define TLS_ALERT_MISSING_EXTENSION     109
%define TLS_ALERT_UNSUPPORTED_EXTENSION 110
%define TLS_ALERT_NO_APP_PROTOCOL       120

; ----------------------------------------------------------------------------
; Handshake Roles & State Machine States
; ----------------------------------------------------------------------------
%define TLS_ROLE_CLIENT                 0
%define TLS_ROLE_SERVER                 1

%define TLS_STATE_START                 0
%define TLS_STATE_RECV_CH               1
%define TLS_STATE_SEND_SH               2
%define TLS_STATE_SEND_EE               3
%define TLS_STATE_SEND_CERT             4
%define TLS_STATE_SEND_CV               5
%define TLS_STATE_SEND_FIN              6
%define TLS_STATE_WAIT_SH               7
%define TLS_STATE_WAIT_EE               8
%define TLS_STATE_WAIT_CERT             9
%define TLS_STATE_WAIT_CV               10
%define TLS_STATE_WAIT_FIN              11
%define TLS_STATE_CONNECTED             12
%define TLS_STATE_KEY_UPDATING          13
%define TLS_STATE_CLOSED                14
%define TLS_STATE_ERROR                 15

; Configuration flags
%define TLS_CFG_FLAG_REQUIRE_SNI        (1 << 0)
%define TLS_CFG_FLAG_REQUIRE_ALPN       (1 << 1)
%define TLS_CFG_FLAG_PREFER_AES_GCM     (1 << 2)
%define TLS_CFG_FLAG_NO_SESSION_ID      (1 << 3)
%define TLS_CFG_FLAG_PREFER_HTTP11      (1 << 4)

; Internal context flags (tls_hs_ctx.flags)
%define TLS_CTX_FLAG_HS_KEYS_READY      (1 << 0)
%define TLS_CTX_FLAG_APP_KEYS_READY     (1 << 1)
%define TLS_CTX_FLAG_KU_RECIPROCAL      (1 << 2)
%define TLS_CTX_FLAG_CCS_CONSUMED       (1 << 3)
%define TLS_CTX_FLAG_PEER_CERT_PUB_OK   (1 << 4)
%define TLS_CTX_FLAG_PEER_VERIFIED      (1 << 5)

; Context magic
%define TLS_HS_CTX_MAGIC                0x544C5348  ; "TLSH"

; Record sequence limits
%define TLS_SEQ_LIMIT_CHACHA20          0xFFFFFFFFFFFFFFFF
%define TLS_SEQ_LIMIT_AES128_GCM        (1 << 24)

; ----------------------------------------------------------------------------
; tls_hs_config (128 bytes)
;   Caller configuration passed to tls_hs_init.
; ----------------------------------------------------------------------------
struc tls_hs_config
    .role:                  resd 1  ; TLS_ROLE_CLIENT (0) or TLS_ROLE_SERVER (1)
    .cipher_pref:           resd 1  ; AEGIS_CIPHER_* (0 = default preference)
    .alpn_mask:             resd 1  ; bitmask of TLS_ALPN_MASK_*
    .flags:                 resd 1  ; TLS_CFG_FLAG_*
    .hash_vt:               resq 1  ; aegis_hash_vtable*
    .kex_vt:                resq 1  ; aegis_kex_vtable*
    .aead_vt:               resq 1  ; aegis_aead_vtable* (optional for handshake-only)
    .env_cbs:               resq 1  ; aegis_env_cbs*
    .local_privkey:         resq 1  ; 32B Ed25519 private seed (server signing)
    .local_pubkey:          resq 1  ; 32B Ed25519 public key
    .local_cert:            resq 1  ; raw cert/X.509 DER bytes (optional)
    .local_cert_len:        resq 1  ; byte length of local_cert
    .peer_expected_pubkey:  resq 1  ; optional 32B Ed25519 pubkey expected from peer
    .sni_name:              resq 1  ; SNI hostname pointer (optional)
    .sni_len:               resq 1  ; SNI hostname length
    .key_update_cb:         resq 1  ; (cb_ctx, dir, aegis_key_material*) -> status
    .key_update_ctx:        resq 1  ; opaque user context for key_update_cb
    .reserved:              resq 1  ; pad to 128 bytes
endstruc
%define TLS_HS_CONFIG_SIZE 128

; ----------------------------------------------------------------------------
; tls_ext_view (96 bytes)
;   Parsed representation of extensions from ClientHello / ServerHello / EE.
; ----------------------------------------------------------------------------
struc tls_ext_view
    .present_mask:          resd 1  ; TLS_EXT_BIT_* bitmask of seen extensions
    .supported_versions_ok: resd 1  ; 1 if 0x0304 supported/selected
    .has_x25519:            resd 1  ; 1 if supported_groups includes 0x001d
    .has_ed25519:           resd 1  ; 1 if signature_algorithms includes 0x0807
    .has_key_share:         resd 1  ; 1 if valid 32B X25519 key_share parsed
    .alpn_offer_mask:       resd 1  ; bitmask of ALPN protocols offered
    .alpn_selected:         resd 1  ; TLS_ALPN_* selected in SH/EE
    .msg_type_ctx:          resd 1  ; message type being parsed
    .sni_ptr:               resq 1  ; pointer to hostname inside input buffer
    .sni_len:               resq 1  ; length of SNI hostname
    .key_share_pub:         resb 32 ; 32B X25519 public key
    .alpn_raw_ptr:          resq 1  ; pointer to single selected ALPN string (EE)
    .alpn_raw_len:          resq 1  ; length of single selected ALPN string (EE)
endstruc
%define TLS_EXT_VIEW_SIZE 96

; ----------------------------------------------------------------------------
; tls_hs_ctx (~17,968 bytes, 16-byte aligned)
;   Complete self-contained TLS 1.3 handshake state, key schedule, and buffers.
; ----------------------------------------------------------------------------
struc tls_hs_ctx
    .magic:                 resd 1  ; TLS_HS_CTX_MAGIC
    .role:                  resd 1  ; TLS_ROLE_CLIENT / TLS_ROLE_SERVER
    .state:                 resd 1  ; current TLS_STATE_*
    .prev_state:            resd 1  ; previous TLS_STATE_*
    .selected_cipher:       resd 1  ; AEGIS_CIPHER_CHACHA20_POLY1305 / AES_128_GCM
    .selected_alpn:         resd 1  ; TLS_ALPN_*
    .flags:                 resd 1  ; TLS_CTX_FLAG_*
    .key_epoch:             resd 1  ; 0=none, 1=handshake, 2+=application
    .last_alert_level:      resb 1  ; TLS_ALERT_LEVEL_*
    .last_alert_desc:       resb 1  ; TLS_ALERT_*
    .pending_ku_send:       resb 1  ; 1 if reciprocal KeyUpdate(0) must be sent
    .pending_alert_send:    resb 1  ; 1 if alert record should be emitted
    .reserved0:             resd 1  ; alignment pad
    .last_error:            resq 1  ; last negative AEGIS_ERR_* code

    ; Embedded copy of configuration (128 bytes)
    .cfg:                   resb TLS_HS_CONFIG_SIZE

    ; Randoms & legacy session ID (72 bytes)
    .client_random:         resb 32
    .server_random:         resb 32
    .legacy_session_id:     resb 32
    .legacy_session_id_len: resq 1

    ; ECDHE X25519 key pair & shared secret (128 bytes)
    .local_x25519_priv:     resb 32
    .local_x25519_pub:      resb 32
    .peer_x25519_pub:       resb 32
    .shared_secret:         resb 32

    ; Peer Ed25519 identity & SNI copy (296 bytes)
    .peer_ed25519_pub:      resb 32
    .sni_buf:               resb 256
    .sni_len:               resq 1

    ; RFC 8446 §7.1 Key Schedule Secrets & Transcript Digests (448 bytes)
    .early_secret:          resb 32
    .derived_early:         resb 32
    .handshake_secret:      resb 32
    .client_hs_traffic:     resb 32
    .server_hs_traffic:     resb 32
    .derived_hs:            resb 32
    .master_secret:         resb 32
    .client_ap_traffic:     resb 32
    .server_ap_traffic:     resb 32
    .exporter_master:       resb 32
    .resumption_master:     resb 32
    .th_ch_sh:              resb 32
    .th_server_fin:         resb 32
    .th_client_fin:         resb 32

    ; Derived active key materials (4 * 128 = 512 bytes)
    .hs_read_key:           resb AEGIS_KEY_MATERIAL_SIZE
    .hs_write_key:          resb AEGIS_KEY_MATERIAL_SIZE
    .app_read_key:          resb AEGIS_KEY_MATERIAL_SIZE
    .app_write_key:         resb AEGIS_KEY_MATERIAL_SIZE

    ; Handshake message 4-byte header + reassembly accumulator (8208 bytes)
    .hdr_buf:               resb 4
    .hdr_filled:            resd 1  ; 0..4
    .cur_msg_type:          resd 1  ; parsed u8
    .cur_msg_len:           resd 1  ; parsed u24 BE
    .msg_filled:            resd 1  ; 0..cur_msg_len
    .reserved1:             resd 1  ; keep msg_buf 16-byte aligned
    .msg_buf:               resb TLS_HS_MAX_MSG_LEN

    ; Transcript buffer (8208 bytes)
    .transcript_len:        resq 1
    .transcript_cap:        resq 1
    .transcript_buf:        resb TLS_HS_TRANSCRIPT_CAP

    ; Last parsed extension view (96 bytes)
    .ext_view:              resb TLS_EXT_VIEW_SIZE
endstruc
%define TLS_HS_CTX_SIZE tls_hs_ctx_size

; ----------------------------------------------------------------------------
; Wire-cursor helper struct (24 bytes) for bounds-checked decoding/encoding
; ----------------------------------------------------------------------------
struc tls_cursor
    .base:  resq 1
    .pos:   resq 1
    .len:   resq 1
endstruc
%define TLS_CURSOR_SIZE 24

%endif ; AEGIS_TLS_HANDSHAKE_INC
