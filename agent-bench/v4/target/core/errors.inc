; ============================================================================
; core/errors.inc — Canonical AegisWS status & error codes (READ-ONLY)
; ============================================================================
%ifndef AEGIS_CORE_ERRORS_INC
%define AEGIS_CORE_ERRORS_INC

%define AEGIS_OK                    0
%define AEGIS_ERR_INVAL            -1
%define AEGIS_ERR_NOMEM            -2
%define AEGIS_ERR_AGAIN            -3
%define AEGIS_ERR_BAD_MAC          -4
%define AEGIS_ERR_OVERFLOW         -5
%define AEGIS_ERR_RECORD_OVERFLOW  -6
%define AEGIS_ERR_PROTOCOL         -7
%define AEGIS_ERR_UTF8             -8
%define AEGIS_ERR_SEQ_LIMIT        -9
%define AEGIS_ERR_BACKPRESSURE     -10
%define AEGIS_ERR_ALERT            -11
%define AEGIS_ERR_TOO_LARGE        -12
%define AEGIS_ERR_AUTH             -13
%define AEGIS_ERR_RATELIMIT        -14
%define AEGIS_ERR_NOT_FOUND        -15
%define AEGIS_ERR_CLOSED           -16
%define AEGIS_ERR_IO               -17
%define AEGIS_ERR_UNSUPPORTED      -18
%define AEGIS_ERR_BAD_STATE        -19

%endif
