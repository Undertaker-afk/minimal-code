; ============================================================================
; src/crypto_hash/crypto_hash.inc — Shared constants, structs & ABI macros
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; File Map:
;   crypto_hash.inc  - Constants, struct layouts, ABI frame macros, externs
;   info.asm         - Component metadata, vtable population, KAT self-test
;   sha256.asm       - FIPS 180-4 SHA-256 (streaming, one-shot, clone, slice)
;   sha1.asm         - FIPS 180-4 / RFC 3174 SHA-1 (streaming, one-shot, clone)
;   hmac.asm         - RFC 2104 / RFC 4231 HMAC-SHA256 & HMAC-SHA1
;   hkdf.asm         - RFC 5869 HKDF & RFC 8446 TLS 1.3 key schedule labels
;   digest_util.asm  - Constant-time digest eq, hex codec, stack/buffer wipe
; ============================================================================
%ifndef AEGIS_CRYPTO_HASH_INC
%define AEGIS_CRYPTO_HASH_INC

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"

; ----------------------------------------------------------------------------
; Algorithm Identifiers
; ----------------------------------------------------------------------------
%define CRYPTO_HASH_ALG_NONE        0
%define CRYPTO_HASH_ALG_SHA256      1
%define CRYPTO_HASH_ALG_SHA1        2
%define CRYPTO_HASH_ALG_HMAC_SHA256 3
%define CRYPTO_HASH_ALG_HMAC_SHA1   4

; ----------------------------------------------------------------------------
; SHA-256 Constants (FIPS 180-4)
; ----------------------------------------------------------------------------
%define SHA256_BLOCK_SIZE           64
%define SHA256_DIGEST_SIZE          32
%define SHA256_STATE_WORDS          8
%define SHA256_ROUNDS               64
%define SHA256_PAD_BOUNDARY         56
%define SHA256_MAX_BYTES            0x1FFFFFFFFFFFFFFF

; ----------------------------------------------------------------------------
; SHA-1 Constants (FIPS 180-4 / RFC 3174)
; ----------------------------------------------------------------------------
%define SHA1_BLOCK_SIZE             64
%define SHA1_DIGEST_SIZE            20
%define SHA1_STATE_WORDS            5
%define SHA1_ROUNDS                 80
%define SHA1_PAD_BOUNDARY           56
%define SHA1_MAX_BYTES              0x1FFFFFFFFFFFFFFF

; ----------------------------------------------------------------------------
; HMAC Constants (RFC 2104 / RFC 4231)
; ----------------------------------------------------------------------------
%define HMAC_BLOCK_SIZE             64
%define HMAC_IPAD_BYTE              0x36
%define HMAC_OPAD_BYTE              0x5C

; ----------------------------------------------------------------------------
; HKDF & TLS 1.3 Key Schedule Constants (RFC 5869 / RFC 8446 §7.1)
; ----------------------------------------------------------------------------
%define HKDF_HASH_LEN               32
%define HKDF_MAX_BLOCKS             255
%define HKDF_MAX_OKM_LEN            8160        ; 255 * 32 bytes

%define TLS13_LABEL_PREFIX_LEN      6           ; "tls13 "
%define TLS13_MAX_LABEL_LEN         249         ; 255 - 6
%define TLS13_MAX_CONTEXT_LEN       255
; Max HkdfLabel = 2 (len) + 1 (lbl_len) + 255 (lbl) + 1 (ctx_len) + 255 (ctx)
%define TLS13_HKDF_LABEL_MAX_LEN    514
%define TLS13_HKDF_LABEL_BUF_SIZE   528         ; 16-byte aligned stack slot

; ----------------------------------------------------------------------------
; Capability Bitflags (aegis_component_info.flags)
; ----------------------------------------------------------------------------
%define CRYPTO_HASH_CAP_SHA256      (1 << 0)
%define CRYPTO_HASH_CAP_SHA1        (1 << 1)
%define CRYPTO_HASH_CAP_HMAC        (1 << 2)
%define CRYPTO_HASH_CAP_HKDF        (1 << 3)
%define CRYPTO_HASH_CAP_TLS13       (1 << 4)
%define CRYPTO_HASH_CAP_CONSTTIME   (1 << 5)
%define CRYPTO_HASH_CAP_SSE2        (1 << 6)
%define CRYPTO_HASH_CAP_ALL         0x7F

; ----------------------------------------------------------------------------
; SHA-256 Streaming Context (112 bytes, 16-byte size multiple)
; ----------------------------------------------------------------------------
struc sha256_ctx
    .state:       resd 8            ; H[0..7] in host little-endian order
    .total_bytes: resq 1            ; Total input bytes processed (< 2^61)
    .buf_len:     resq 1            ; Valid bytes in .buf [0..63]
    .buf:         resb 64           ; Partial 64-byte input block
endstruc
%define SHA256_CTX_SIZE             112

; ----------------------------------------------------------------------------
; SHA-1 Streaming Context (112 bytes, 16-byte size multiple)
; ----------------------------------------------------------------------------
struc sha1_ctx
    .state:       resd 5            ; H[0..4] in host little-endian order
    .reserved0:   resd 1            ; Explicit alignment padding
    .total_bytes: resq 1            ; Total input bytes processed (< 2^61)
    .buf_len:     resq 1            ; Valid bytes in .buf [0..63]
    .buf:         resb 64           ; Partial 64-byte input block
    .reserved1:   resq 1            ; Pad struct size to 112 bytes
endstruc
%define SHA1_CTX_SIZE               112

; ----------------------------------------------------------------------------
; HMAC-SHA256 Streaming Context (224 bytes)
;   Pre-absorbs ipad/opad blocks during init so stack key copies are wiped
;   immediately and finalization only hashes the 32-byte inner digest.
; ----------------------------------------------------------------------------
struc hmac_sha256_ctx
    .inner:       resb SHA256_CTX_SIZE
    .outer:       resb SHA256_CTX_SIZE
endstruc
%define HMAC_SHA256_CTX_SIZE        224

; ----------------------------------------------------------------------------
; HMAC-SHA1 Streaming Context (224 bytes)
; ----------------------------------------------------------------------------
struc hmac_sha1_ctx
    .inner:       resb SHA1_CTX_SIZE
    .outer:       resb SHA1_CTX_SIZE
endstruc
%define HMAC_SHA1_CTX_SIZE          224

; ----------------------------------------------------------------------------
; Dual-ABI Preservation Prologue / Epilogue Macros
; ----------------------------------------------------------------------------
; Internal calling convention uses SysV AMD64 argument registers:
;   rdi, rsi, rdx, rcx, r8, r9 -> rax
;
; CH_PROLOGUE [frame_bytes]:
;   Preserves rdi, rsi (Win64 non-volatile) AND rbx, rbp, r12..r15 (both ABIs),
;   allocates frame_bytes (must be multiple of 16), aligns rsp to 16 bytes,
;   and sets rbp = rsp for uniform [rbp + offset] local addressing.
;
; CH_PROLOGUE_SSE [frame_bytes]:
;   Same as CH_PROLOGUE, and additionally saves/restores xmm6..xmm15 on Win64.
;   rbp continues to point to the [0 .. frame_bytes-1] local buffer while
;   rsp remains 16-byte aligned below the XMM save region.
;
; IMPORTANT: For functions taking a 7th argument on stack (e.g. hkdf_expand_label),
; load [rsp + 8] BEFORE invoking CH_PROLOGUE / CH_PROLOGUE_SSE.
; ----------------------------------------------------------------------------
%macro CH_PROLOGUE 0-1 0
    push rdi
    push rsi
    FN_PROLOGUE %1
%endmacro

%macro CH_EPILOGUE 0-1 0
    add rsp, (8 + %1)
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    pop rsi
    pop rdi
    ret
%endmacro

%macro CH_PROLOGUE_SSE 0-1 0
    push rdi
    push rsi
    FN_PROLOGUE %1
    WIN64_SAVE_XMM6_15
%endmacro

%macro CH_EPILOGUE_SSE 0-1 0
    WIN64_RESTORE_XMM6_15
    add rsp, (8 + %1)
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    pop rsi
    pop rdi
    ret
%endmacro

; ----------------------------------------------------------------------------
; Core Utility Imports (target/core/mem.asm)
; ----------------------------------------------------------------------------
extern aegis_memcpy
extern aegis_memset
%ifndef AEGIS_CORE_TEST_INC
extern aegis_consttime_eq
%endif
extern aegis_zeroize
extern aegis_bswap32
extern aegis_bswap64

; ----------------------------------------------------------------------------
; Module Cross-File Symbols
; ----------------------------------------------------------------------------
%ifndef CRYPTO_HASH_IMPL_INFO
extern crypto_hash_component_info
extern crypto_hash_fill_vtable
extern crypto_hash_get_vtable
extern crypto_hash_algorithm_digest_size
extern crypto_hash_algorithm_block_size
extern crypto_hash_self_test
%endif

%ifndef CRYPTO_HASH_IMPL_SHA256
extern sha256_init
extern sha256_compress_block
extern sha256_compress_blocks
extern sha256_update
extern sha256_final
extern sha256_hash
extern sha256_clone
extern sha256_zeroize
extern sha256_hash_buf
extern sha256_hash_slice
extern sha256_update_slice
%endif

%ifndef CRYPTO_HASH_IMPL_SHA1
extern sha1_init
extern sha1_compress_block
extern sha1_compress_blocks
extern sha1_update
extern sha1_final
extern sha1_hash
extern sha1_clone
extern sha1_zeroize
extern sha1_hash_slice
%endif

%ifndef CRYPTO_HASH_IMPL_HMAC
extern hmac_sha256_init
extern hmac_sha256_update
extern hmac_sha256_final
extern hmac_sha256
extern hmac_sha256_zeroize
extern hmac_sha256_verify
extern hmac_sha1_init
extern hmac_sha1_update
extern hmac_sha1_final
extern hmac_sha1
extern hmac_sha1_zeroize
%endif

%ifndef CRYPTO_HASH_IMPL_HKDF
extern hkdf_extract
extern hkdf_expand
extern hkdf_expand_label
extern tls13_derive_secret
extern derive_secret
extern tls13_derive_secret_msg
extern tls13_derive_traffic_keys
extern tls13_finished_key
extern tls13_key_update_secret
%endif

%ifndef CRYPTO_HASH_IMPL_UTIL
extern crypto_digest_eq
extern crypto_hex_encode
extern crypto_hex_decode
extern crypto_wipe_stack
extern crypto_zeroize
extern crypto_xor_bytes
%endif

%endif ; AEGIS_CRYPTO_HASH_INC
