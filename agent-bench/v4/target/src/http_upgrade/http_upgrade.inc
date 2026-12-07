; ============================================================================
; http_upgrade/http_upgrade.inc — Constants, Statuses, Structs & Prototypes
; ============================================================================
; Module: http_upgrade (Worker w6)
; Scope:  HTTP/1.1 WebSocket Upgrade Parser, Header Lookup & Token-List Matcher,
;         Strict Base64 Codec + SHA-1 Sec-WebSocket-Accept, RFC 6455 / RFC 7692
;         Subprotocol & permessage-deflate Negotiation, and Response Builder.
; ISA:    x86-64 + SSE2 only, Dual-ABI (win64 / elf64) via core/abi.inc.
; ============================================================================
%ifndef AEGIS_HTTP_UPGRADE_INC
%define AEGIS_HTTP_UPGRADE_INC

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; Protocol & Buffer Limits
; ----------------------------------------------------------------------------
%define HTTP_DEFAULT_MAX_HEADER_BYTES   8192
%define HTTP_MIN_MAX_HEADER_BYTES       128
%define HTTP_HARD_MAX_HEADER_BYTES      65536
%define HTTP_DEFAULT_HDR_CAP            64
%define HTTP_MAX_REQUEST_LINE_BYTES     4096
%define HTTP_MAX_SUBPROTOCOL_LEN        128
%define HTTP_EXT_BUF_CAP                128

; ----------------------------------------------------------------------------
; HTTP Status Codes
; ----------------------------------------------------------------------------
%define HTTP_STATUS_SWITCHING_PROTOCOLS 101
%define HTTP_STATUS_BAD_REQUEST         400
%define HTTP_STATUS_UNAUTHORIZED        401
%define HTTP_STATUS_FORBIDDEN           403
%define HTTP_STATUS_NOT_FOUND           404
%define HTTP_STATUS_METHOD_NOT_ALLOWED  405
%define HTTP_STATUS_UPGRADE_REQUIRED    426
%define HTTP_STATUS_HDR_FIELDS_LARGE    431

; ----------------------------------------------------------------------------
; Parser States & Flags
; ----------------------------------------------------------------------------
%define HTTP_PARSE_INIT                 0
%define HTTP_PARSE_SCANNING             1
%define HTTP_PARSE_DONE                 2
%define HTTP_PARSE_ERROR                3

%define HTTP_FLAG_STRICT_CRLF           (1 << 0)
%define HTTP_FLAG_ALLOW_ABS_TARGET      (1 << 1)
%define HTTP_FLAG_REQUIRE_HOST          (1 << 2)
%define HTTP_DEFAULT_FLAGS              (HTTP_FLAG_STRICT_CRLF | HTTP_FLAG_ALLOW_ABS_TARGET | HTTP_FLAG_REQUIRE_HOST)

; Header entry flags
%define HTTP_HDR_FLAG_NONE              0
%define HTTP_HDR_FLAG_STD_HOST          (1 << 0)
%define HTTP_HDR_FLAG_STD_UPGRADE       (1 << 1)
%define HTTP_HDR_FLAG_STD_CONNECTION    (1 << 2)
%define HTTP_HDR_FLAG_STD_WS_KEY        (1 << 3)
%define HTTP_HDR_FLAG_STD_WS_VER        (1 << 4)
%define HTTP_HDR_FLAG_STD_WS_PROTO      (1 << 5)
%define HTTP_HDR_FLAG_STD_WS_EXT        (1 << 6)
%define HTTP_HDR_FLAG_STD_ORIGIN        (1 << 7)
%define HTTP_HDR_FLAG_STD_AUTH          (1 << 8)
%define HTTP_HDR_FLAG_SMUGGLE_CL        (1 << 9)
%define HTTP_HDR_FLAG_SMUGGLE_TE        (1 << 10)

; ----------------------------------------------------------------------------
; Rejection Reason Codes (stored in req.rej_reason and ws_negotiated.rej_reason)
; ----------------------------------------------------------------------------
%define HTTP_REJ_NONE                   0
%define HTTP_REJ_INVAL_ARG              1
%define HTTP_REJ_REQ_LINE               2
%define HTTP_REJ_METHOD                 3
%define HTTP_REJ_TARGET                 4
%define HTTP_REJ_VERSION                5
%define HTTP_REJ_BARE_LF                6
%define HTTP_REJ_NUL_BYTE               7
%define HTTP_REJ_OBS_FOLD               8
%define HTTP_REJ_DUP_CL                 9
%define HTTP_REJ_TE_CL                  10
%define HTTP_REJ_BAD_CL                 11
%define HTTP_REJ_BAD_TE                 12
%define HTTP_REJ_BAD_HDR_NAME           13
%define HTTP_REJ_BAD_HDR_VAL            14
%define HTTP_REJ_TOO_LARGE              15
%define HTTP_REJ_TOO_MANY_HDRS          16
%define HTTP_REJ_MISSING_HOST           17
%define HTTP_REJ_DUP_HOST               18
%define HTTP_REJ_BAD_UPGRADE            19
%define HTTP_REJ_BAD_CONN               20
%define HTTP_REJ_BAD_WS_KEY             21
%define HTTP_REJ_BAD_WS_VER             22
%define HTTP_REJ_UNSUPPORTED_WS_VER     23
%define HTTP_REJ_ORIGIN_DENIED          24
%define HTTP_REJ_AUTH_FAILED            25
%define HTTP_REJ_PATH_MISMATCH          26
%define HTTP_REJ_BAD_SUBPROTO           27
%define HTTP_REJ_BODY_NOT_ALLOWED       28
%define HTTP_REJ_MAX_CODE               28

; ----------------------------------------------------------------------------
; WebSocket & Base64 / SHA-1 Constants
; ----------------------------------------------------------------------------
%define WS_KEY_RAW_LEN                  16
%define WS_KEY_B64_LEN                  24
%define WS_ACCEPT_B64_LEN               28
%define WS_GUID_LEN                     36
%define WS_VERSION_13                   13
%define HTTP_SHA1_DIGEST_SIZE           20
%define HTTP_SHA1_BLOCK_SIZE            64

; RFC 7692 permessage-deflate window bit bounds
%define WS_DEFLATE_MIN_WBITS            8
%define WS_DEFLATE_MAX_WBITS            15
%define WS_DEFLATE_DEFAULT_WBITS        15

; Sentinel for absent header index
%define HTTP_HDR_NONE                   -1

; ----------------------------------------------------------------------------
; http_hdr_entry (40 bytes) — Zero-copy parsed header name/value slices
; ----------------------------------------------------------------------------
struc http_hdr_entry
    .name_ptr: resq 1
    .name_len: resq 1
    .val_ptr:  resq 1
    .val_len:  resq 1
    .flags:    resq 1
endstruc
%define HTTP_HDR_ENTRY_SIZE 40

; ----------------------------------------------------------------------------
; http_req_view (280 bytes) — Incremental HTTP/1.1 request parser state & view
; ----------------------------------------------------------------------------
struc http_req_view
    .state:            resq 1   ; HTTP_PARSE_*
    .flags:            resq 1   ; HTTP_FLAG_*
    .rej_reason:       resq 1   ; HTTP_REJ_*
    .http_status_hint: resq 1   ; 400 / 405 / 426 / 431 on error, 0 on ok
    .method_ptr:       resq 1   ; slice: HTTP method ("GET")
    .method_len:       resq 1
    .target_ptr:       resq 1   ; slice: raw request-target ("/ws?room=1")
    .target_len:       resq 1
    .path_ptr:         resq 1   ; slice: path before '?' ("/ws")
    .path_len:         resq 1
    .query_ptr:        resq 1   ; slice: query after '?' ("room=1"), or 0
    .query_len:        resq 1
    .version_ptr:      resq 1   ; slice: HTTP version ("HTTP/1.1")
    .version_len:      resq 1
    .hdrs_ptr:         resq 1   ; caller-owned array of http_hdr_entry
    .hdr_count:        resq 1   ; parsed header count
    .hdr_cap:          resq 1   ; array capacity in entries
    .max_header_bytes: resq 1   ; max total header block bytes (default 8192)
    .raw_buf_ptr:      resq 1   ; last scanned buffer ptr for incremental resume
    .scan_pos:         resq 1   ; incremental scan cursor
    .crlf_state:       resq 1   ; 0..4 state machine for \r\n\r\n detection
    .header_end_off:   resq 1   ; byte offset immediately after \r\n\r\n
    .req_line_end_off: resq 1   ; byte offset of first \r\n
    .cl_count:         resq 1   ; number of Content-Length headers seen
    .content_length:   resq 1   ; parsed Content-Length value
    .has_te:           resq 1   ; 1 if Transfer-Encoding seen
    .host_count:       resq 1   ; number of Host headers seen
    .upgrade_idx:      resq 1   ; cached index of Upgrade (-1 if absent)
    .connection_idx:   resq 1   ; cached index of Connection (-1 if absent)
    .ws_key_idx:       resq 1   ; cached index of Sec-WebSocket-Key (-1 if absent)
    .ws_ver_idx:       resq 1   ; cached index of Sec-WebSocket-Version (-1 if absent)
    .ws_proto_idx:     resq 1   ; cached index of Sec-WebSocket-Protocol (-1 if absent)
    .ws_ext_idx:       resq 1   ; cached index of Sec-WebSocket-Extensions (-1 if absent)
    .origin_idx:       resq 1   ; cached index of Origin (-1 if absent)
    .auth_idx:         resq 1   ; cached index of Authorization (-1 if absent)
endstruc
%define HTTP_REQ_VIEW_SIZE 280

; ----------------------------------------------------------------------------
; ws_upgrade_cfg (128 bytes) — Server WebSocket upgrade policy & negotiation cfg
; ----------------------------------------------------------------------------
struc ws_upgrade_cfg
    .max_header_bytes:           resq 1 ; 0 -> HTTP_DEFAULT_MAX_HEADER_BYTES (8192)
    .strict_mode:                resq 1 ; non-zero -> enforce strict CRLF & checks
    .hash_vtable:                resq 1 ; aegis_hash_vtable* or NULL (fallback SHA-1)
    .allowed_origins_ptr:        resq 1 ; aegis_slice* array or NULL
    .allowed_origins_cnt:        resq 1 ; 0 -> allow any origin
    .subprotocols_ptr:           resq 1 ; aegis_slice* ordered server preferences
    .subprotocols_cnt:           resq 1 ; count of server subprotocols
    .allow_deflate:              resq 1 ; 0 = reject/ignore deflate, 1 = allow
    .server_no_context_takeover: resq 1 ; 1 = force server_no_context_takeover
    .client_no_context_takeover: resq 1 ; 1 = force client_no_context_takeover
    .server_max_window_bits:     resq 1 ; 0 (default 15) or 8..15
    .client_max_window_bits:     resq 1 ; 0 (default 15) or 8..15
    .auth_cb:                    resq 1 ; (ctx, auth_ptr, auth_len, req*) -> AEGIS_OK / ERR
    .auth_ctx:                   resq 1 ; opaque user pointer for auth_cb
    .required_path_ptr:          resq 1 ; optional expected path or NULL
    .required_path_len:          resq 1 ; 0 -> accept any path
endstruc
%define WS_UPGRADE_CFG_SIZE 128

; ----------------------------------------------------------------------------
; ws_negotiated (256 bytes) — Output of WebSocket handshake & negotiation
; ----------------------------------------------------------------------------
struc ws_negotiated
    .status_code:              resq 1   ; 101 on accept, else 400/401/405/426/431
    .rej_reason:               resq 1   ; HTTP_REJ_*
    .accept_key:               resb 28  ; 28-byte Base64 Sec-WebSocket-Accept
    .accept_pad:               resb 4   ; alignment padding
    .accept_len:               resq 1   ; 28 on 101, else 0
    .subprotocol_ptr:          resq 1   ; slice into server preference or request
    .subprotocol_len:          resq 1   ; 0 if none negotiated
    .deflate_enabled:          resq 1   ; 1 if permessage-deflate negotiated
    .server_no_ctx_takeover:   resq 1   ; 0 or 1
    .client_no_ctx_takeover:   resq 1   ; 0 or 1
    .server_max_wbits:         resq 1   ; 0 (omit/15) or 8..15
    .client_max_wbits:         resq 1   ; 0 (omit/15) or 8..15
    .client_max_wbits_offered: resq 1   ; 1 if client offered client_max_window_bits
    .ext_header_buf:           resb 128 ; formatted Sec-WebSocket-Extensions value
    .ext_header_len:           resq 1   ; length in ext_header_buf
endstruc
%define WS_NEGOTIATED_SIZE 256

; ----------------------------------------------------------------------------
; http_sha1_ctx (96 bytes) — Self-contained SHA-1 fallback state
; ----------------------------------------------------------------------------
struc http_sha1_ctx
    .state: resd 5              ; H0..H4
    .pad:   resd 1
    .count: resq 1              ; total bytes processed
    .buf:   resb 64             ; 512-bit block buffer
endstruc
%define HTTP_SHA1_CTX_SIZE 96

; ----------------------------------------------------------------------------
; External core symbols used by http_upgrade
; ----------------------------------------------------------------------------
extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern aegis_ring_peek
extern aegis_ring_avail_read

; ----------------------------------------------------------------------------
; Public Module Exports (info.asm)
; ----------------------------------------------------------------------------
extern http_upgrade_component_info
extern http_upgrade_version
extern http_upgrade_default_cfg
extern http_upgrade_status_reason
extern http_upgrade_rej_reason_str

; ----------------------------------------------------------------------------
; Request Parser Exports (http_req.asm)
; ----------------------------------------------------------------------------
extern http_req_init
extern http_req_reset
extern http_req_set_flags
extern http_req_parse
extern http_req_scan_ring

; ----------------------------------------------------------------------------
; Header Lookup & Token Matcher Exports (http_headers.asm)
; ----------------------------------------------------------------------------
extern http_ascii_tolower
extern http_slice_eq
extern http_slice_eq_ci
extern http_trim_ows
extern http_hdr_find
extern http_hdr_find_next
extern http_hdr_count
extern http_token_list_contains_ci
extern http_token_list_iter
extern http_ws_validate_key
extern http_ws_validate_version
extern http_validate_upgrade_headers

; ----------------------------------------------------------------------------
; Base64 & SHA-1 / Sec-WebSocket-Accept Exports (base64.asm)
; ----------------------------------------------------------------------------
extern http_base64_encode
extern http_base64_decode_strict
extern http_sha1_init
extern http_sha1_update
extern http_sha1_final
extern http_sha1_fallback
extern ws_compute_accept_key
extern ws_compute_accept_key_vtable

; ----------------------------------------------------------------------------
; Negotiation Exports (http_negotiate.asm)
; ----------------------------------------------------------------------------
extern ws_negotiate_subprotocol
extern ws_negotiate_extensions
extern ws_upgrade_handshake

; ----------------------------------------------------------------------------
; Response Builder Exports (http_resp.asm)
; ----------------------------------------------------------------------------
extern http_resp_build_101
extern http_resp_build_error
extern http_resp_build_400
extern http_resp_build_401
extern http_resp_build_405
extern http_resp_build_426
extern http_resp_build_431
extern http_resp_build_from_negotiated
extern http_resp_write_ring

%endif
