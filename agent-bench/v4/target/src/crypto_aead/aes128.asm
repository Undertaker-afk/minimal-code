; ============================================================================
; src/crypto_aead/aes128.asm — Software FIPS 197 AES-128 & GCTR (x86-64+SSE2)
; ============================================================================
; Baseline x86-64 software AES-128 (NO AES-NI / AVX):
;   - aes128_sbox_ct_byte    : Algebraic constant-time GF(2^8) S-box (0 tables)
;   - aes128_expand_key      : FIPS 197 11-round key schedule (176 bytes)
;   - aes128_encrypt_block   : Fast Te0-table + ShiftRows/MixColumns encrypt
;   - aes128_encrypt_block_ct: Constant-time algebraic SubBytes + MixColumns
;   - aes128_inc32           : NIST SP 800-38D big-endian inc32 on ctr[12..15]
;   - aes128_ctr_xor         : GCTR stream encryption/decryption (fast path)
;   - aes128_ctr_xor_ct      : GCTR stream encryption/decryption (CT path)
;   - aes128_ctx_zeroize     : Zeroize aegis_aes128_ctx
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

section .rodata
    align 16
; FIPS 197 AES S-Box (256 bytes)
_aes_sbox:
    db 0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76
    db 0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0
    db 0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15
    db 0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75
    db 0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84
    db 0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf
    db 0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8
    db 0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2
    db 0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73
    db 0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb
    db 0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79
    db 0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08
    db 0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a
    db 0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e
    db 0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf
    db 0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16

    align 16
; FIPS 197 Round Constants (Rcon[1..10] in low byte)
_aes_rcon:
    dd 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36

    align 16
; Te0 table: Te0[x] = (03*S[x] << 24) | (S[x] << 16) | (S[x] << 8) | (02*S[x])
; Te1, Te2, Te3 are obtained by rol32(Te0[x], 8 / 16 / 24).
_aes_te0:
    dd 0xa56363c6,0x847c7cf8,0x997777ee,0x8d7b7bf6,0x0df2f2ff,0xbd6b6bd6,0xb16f6fde,0x54c5c591
    dd 0x50303060,0x03010102,0xa96767ce,0x7d2b2b56,0x19fefee7,0x62d7d7b5,0xe6abab4d,0x9a7676ec
    dd 0x45caca8f,0x9d82821f,0x40c9c989,0x877d7dfa,0x15fafaef,0xeb5959b2,0xc947478e,0x0bf0f0fb
    dd 0xecadad41,0x67d4d4b3,0xfda2a25f,0xeaafaf45,0xbf9c9c23,0xf7a4a453,0x967272e4,0x5bc0c09b
    dd 0xc2b7b775,0x1cfdfde1,0xae93933d,0x6a26264c,0x5a36366c,0x413f3f7e,0x02f7f7f5,0x4fcccc83
    dd 0x5c343468,0xf4a5a551,0x34e5e5d1,0x08f1f1f9,0x937171e2,0x73d8d8ab,0x53313162,0x3f15152a
    dd 0x0c040408,0x52c7c795,0x65232346,0x5ec3c39d,0x28181830,0xa1969637,0x0f05050a,0xb59a9a2f
    dd 0x0907070e,0x36121224,0x9b80801b,0x3de2e2df,0x26ebebcd,0x6927274e,0xcdb2b27f,0x9f7575ea
    dd 0x1b090912,0x9e83831d,0x742c2c58,0x2e1a1a34,0x2d1b1b36,0xb26e6edc,0xee5a5ab4,0xfba0a05b
    dd 0xf65252a4,0x4d3b3b76,0x61d6d6b7,0xceb3b37d,0x7b292952,0x3ee3e3dd,0x712f2f5e,0x97848413
    dd 0xf55353a6,0x68d1d1b9,0x00000000,0x2cededc1,0x60202040,0x1ffcfce3,0xc8b1b179,0xed5b5bb6
    dd 0xbe6a6ad4,0x46cbcb8d,0xd9bebe67,0x4b393972,0xde4a4a94,0xd44c4c98,0xe85858b0,0x4acfcf85
    dd 0x6bd0d0bb,0x2aefefc5,0xe5aaaa4f,0x16fbfbed,0xc5434386,0xd74d4d9a,0x55333366,0x94858511
    dd 0xcf45458a,0x10f9f9e9,0x06020204,0x817f7ffe,0xf05050a0,0x443c3c78,0xba9f9f25,0xe3a8a84b
    dd 0xf35151a2,0xfea3a35d,0xc0404080,0x8a8f8f05,0xad92923f,0xbc9d9d21,0x48383870,0x04f5f5f1
    dd 0xdfbcbc63,0xc1b6b677,0x75dadaaf,0x63212142,0x30101020,0x1affffe5,0x0ef3f3fd,0x6dd2d2bf
    dd 0x4ccdcd81,0x140c0c18,0x35131326,0x2fececc3,0xe15f5fbe,0xa2979735,0xcc444488,0x3917172e
    dd 0x57c4c493,0xf2a7a755,0x827e7efc,0x473d3d7a,0xac6464c8,0xe75d5dba,0x2b191932,0x957373e6
    dd 0xa06060c0,0x98818119,0xd14f4f9e,0x7fdcdca3,0x66222244,0x7e2a2a54,0xab90903b,0x8388880b
    dd 0xca46468c,0x29eeeec7,0xd3b8b86b,0x3c141428,0x79dedea7,0xe25e5ebc,0x1d0b0b16,0x76dbdbad
    dd 0x3be0e0db,0x56323264,0x4e3a3a74,0x1e0a0a14,0xdb494992,0x0a06060c,0x6c242448,0xe45c5cb8
    dd 0x5dc2c29f,0x6ed3d3bd,0xefacac43,0xa66262c4,0xa8919139,0xa4959531,0x37e4e4d3,0x8b7979f2
    dd 0x32e7e7d5,0x43c8c88b,0x5937376e,0xb76d6dda,0x8c8d8d01,0x64d5d5b1,0xd24e4e9c,0xe0a9a949
    dd 0xb46c6cd8,0xfa5656ac,0x07f4f4f3,0x25eaeacf,0xaf6565ca,0x8e7a7af4,0xe9aeae47,0x18080810
    dd 0xd5baba6f,0x887878f0,0x6f25254a,0x722e2e5c,0x241c1c38,0xf1a6a657,0xc7b4b473,0x51c6c697
    dd 0x23e8e8cb,0x7cdddda1,0x9c7474e8,0x211f1f3e,0xdd4b4b96,0xdcbdbd61,0x868b8b0d,0x858a8a0f
    dd 0x907070e0,0x423e3e7c,0xc4b5b571,0xaa6666cc,0xd8484890,0x05030306,0x01f6f6f7,0x120e0e1c
    dd 0xa36161c2,0x5f35356a,0xf95757ae,0xd0b9b969,0x91868617,0x58c1c199,0x271d1d3a,0xb99e9e27
    dd 0x38e1e1d9,0x13f8f8eb,0xb398982b,0x33111122,0xbb6969d2,0x70d9d9a9,0x898e8e07,0xa7949433
    dd 0xb69b9b2d,0x221e1e3c,0x92878715,0x20e9e9c9,0x49cece87,0xff5555aa,0x78282850,0x7adfdfa5
    dd 0x8f8c8c03,0xf8a1a159,0x80898909,0x170d0d1a,0xdabfbf65,0x31e6e6d7,0xc6424284,0xb86868d0
    dd 0xc3414182,0xb0999929,0x772d2d5a,0x110f0f1e,0xcbb0b07b,0xfc5454a8,0xd6bbbb6d,0x3a16162c

section .text
global aes128_sbox_ct_byte
global aes128_expand_key
global aes128_encrypt_block
global aes128_encrypt_block_ct
global aes128_inc32
global aes128_ctr_xor
global aes128_ctr_xor_ct
global aes128_ctx_zeroize

; ============================================================================
; _gf256_mul(al=a, sil=b) -> al = a * b in GF(2^8) / (x^8+x^4+x^3+x+1)
; ----------------------------------------------------------------------------
; Branchless constant-time GF(2^8) multiplication.
; Clobbers: rax, rcx, rdx, rsi.
; ============================================================================
_gf256_mul:
    xor ecx, ecx                    ; accumulator
    mov edx, eax                    ; a
    mov r8d, 8
.loop:
    mov eax, esi
    and eax, 1
    neg eax                         ; mask = -(b & 1)
    and eax, edx
    xor ecx, eax                    ; acc ^= (a & mask)

    mov eax, edx
    shr eax, 7
    neg eax                         ; hi_mask = -(a >> 7)
    shl edx, 1
    and edx, 0xff
    and eax, 0x1b
    xor edx, eax                    ; a = (a << 1) ^ (0x1B & hi_mask)

    shr esi, 1
    dec r8d
    jnz .loop

    movzx eax, cl
    ret

; ============================================================================
; aes128_sbox_ct_byte(edi=x) -> eax = SBox[x & 0xFF]
; ----------------------------------------------------------------------------
; Purpose   : Constant-time algebraic AES S-box using GF(2^8) inversion
;             x^254 followed by the FIPS 197 affine transformation. Performs
;             zero secret-dependent memory lookups.
; Inputs    : edi = input byte (low 8 bits used).
; Return    : eax = S-box output byte [0..255].
; Clobbered : rax, rcx, rdx, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
aes128_sbox_ct_byte:
    FN_PROLOGUE 0
    movzx r12d, dil                 ; x
    ; Compute x^254 via addition chain:
    ;   x2 = x^2, x3 = x2*x, x6 = x3^2, x12 = x6^2, x15 = x12*x3,
    ;   x30 = x15^2, x60 = x30^2, x120 = x60^2, x126 = x120*x6,
    ;   x127 = x126*x, x254 = x127^2
    mov eax, r12d
    mov esi, r12d
    call _gf256_mul                 ; x2
    mov r13d, eax                   ; r13 = x2

    mov esi, r12d
    call _gf256_mul                 ; x3
    mov r14d, eax                   ; r14 = x3

    mov esi, eax
    call _gf256_mul                 ; x6
    mov r15d, eax                   ; r15 = x6

    mov eax, r15d
    mov esi, r15d
    call _gf256_mul                 ; x12
    mov esi, r14d
    call _gf256_mul                 ; x15
    mov esi, eax
    call _gf256_mul                 ; x30
    mov esi, eax
    call _gf256_mul                 ; x60
    mov esi, eax
    call _gf256_mul                 ; x120
    mov esi, r15d
    call _gf256_mul                 ; x126
    mov esi, r12d
    call _gf256_mul                 ; x127
    mov esi, eax
    call _gf256_mul                 ; x254 = x^{-1}

    ; AES affine transform: b ^ rol8(b,1) ^ rol8(b,2) ^ rol8(b,3) ^ rol8(b,4) ^ 0x63
    mov ecx, eax
    mov edx, eax
    rol dl, 1
    xor ecx, edx
    rol dl, 1
    xor ecx, edx
    rol dl, 1
    xor ecx, edx
    rol dl, 1
    xor ecx, edx
    xor ecx, 0x63
    movzx eax, cl
    FN_EPILOGUE 0

; ============================================================================
; aes128_expand_key(rdi=ctx*, rsi=key16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Expand a 16-byte AES-128 key into 11 round keys (176 bytes)
;             in `aegis_aes128_ctx.rk`.
; Inputs    : rdi = aegis_aes128_ctx* ctx (192 bytes)
;             rsi = const uint8_t key[16]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
aes128_expand_key:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; key16*

    mov rdi, r12
    mov rsi, AEGIS_AES128_CTX_SIZE
    call aegis_zeroize

    ; Copy initial 16-byte key into rk[0..15]
    mov rax, [r13 + 0]
    mov [r12 + aegis_aes128_ctx.rk + 0], rax
    mov rax, [r13 + 8]
    mov [r12 + aegis_aes128_ctx.rk + 8], rax

    lea r8, [rel _aes_sbox]
    lea r9, [rel _aes_rcon]
    xor ecx, ecx                    ; round index i = 0..9

.exp_loop:
    ; temp = last dword of current round key (rk[i*16 + 12])
    mov r10, rcx
    shl r10, 4
    mov eax, [r12 + aegis_aes128_ctx.rk + r10 + 12]

    ; RotWord: rotate right by 8 bits in LE (b0,b1,b2,b3 -> b1,b2,b3,b0)
    ror eax, 8

    ; SubWord (4 bytes through S-box)
    movzx edx, al
    movzx r11d, byte [r8 + rdx]
    shr eax, 8
    movzx edx, al
    movzx edx, byte [r8 + rdx]
    shl edx, 8
    or r11d, edx
    shr eax, 8
    movzx edx, al
    movzx edx, byte [r8 + rdx]
    shl edx, 16
    or r11d, edx
    shr eax, 8
    movzx edx, al
    movzx edx, byte [r8 + rdx]
    shl edx, 24
    or r11d, edx

    ; XOR Rcon[i]
    xor r11d, [r9 + rcx*4]

    ; w[i+1, 0..3]
    mov eax, [r12 + aegis_aes128_ctx.rk + r10 + 0]
    xor eax, r11d
    mov [r12 + aegis_aes128_ctx.rk + r10 + 16], eax

    xor eax, [r12 + aegis_aes128_ctx.rk + r10 + 4]
    mov [r12 + aegis_aes128_ctx.rk + r10 + 20], eax

    xor eax, [r12 + aegis_aes128_ctx.rk + r10 + 8]
    mov [r12 + aegis_aes128_ctx.rk + r10 + 24], eax

    xor eax, [r12 + aegis_aes128_ctx.rk + r10 + 12]
    mov [r12 + aegis_aes128_ctx.rk + r10 + 28], eax

    inc ecx
    cmp ecx, AES128_ROUNDS
    jl .exp_loop

    mov dword [r12 + aegis_aes128_ctx.rounds], AES128_ROUNDS
    mov dword [r12 + aegis_aes128_ctx.flags], AEAD_FLAG_INITIALIZED

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; Internal macro: AES_TROUND_COL out_reg, c0, c1, c2, c3, te0_base, rk_val
;   Computes one column of a standard AES round using Te0 and rol32.
;   Clobbers: rax, rdx.
; ----------------------------------------------------------------------------
%macro AES_TROUND_COL 7
    movzx edx, %2b
    mov %1, [%6 + rdx*4]

    mov eax, %3
    shr eax, 8
    movzx edx, al
    mov eax, [%6 + rdx*4]
    rol eax, 8
    xor %1, eax

    mov eax, %4
    shr eax, 16
    movzx edx, al
    mov eax, [%6 + rdx*4]
    rol eax, 16
    xor %1, eax

    mov eax, %5
    shr eax, 24
    mov eax, [%6 + rax*4]
    rol eax, 24
    xor %1, eax

    xor %1, %7
%endmacro

; ============================================================================
; aes128_encrypt_block(rdi=ctx*, rsi=in16*, rdx=out16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Encrypt a single 16-byte block with AES-128 using Te0 T-tables.
; Inputs    : rdi = const aegis_aes128_ctx* ctx
;             rsi = const uint8_t in[16]
;             rdx = uint8_t out[16]
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 16 (4 dwords for intermediate state).
; ============================================================================
aes128_encrypt_block:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov eax, [rdi + aegis_aes128_ctx.flags]
    test eax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    mov r12, rdi                    ; ctx*
    mov r13, rdx                    ; out16*

    ; Load input block and AddRoundKey(0)
    mov r8d,  [rsi + 0]
    mov r9d,  [rsi + 4]
    mov r10d, [rsi + 8]
    mov r11d, [rsi + 12]
    xor r8d,  [r12 + aegis_aes128_ctx.rk + 0]
    xor r9d,  [r12 + aegis_aes128_ctx.rk + 4]
    xor r10d, [r12 + aegis_aes128_ctx.rk + 8]
    xor r11d, [r12 + aegis_aes128_ctx.rk + 12]

    lea r14, [rel _aes_te0]
    mov r15d, 1                     ; round 1..9

.round_loop:
    mov rcx, r15
    shl rcx, 4                      ; round key byte offset

    ; Note: r8..r11 hold s0..s3; compute t0..t3 into [rbp+0..12]
    ; Wait: we need ebx for col0 temp, and [rbp+..] for results
    push r12
    sub rsp, 8                      ; keep 16B alignment? Wait: we don't call inside loop
    ; Better: use ebx, ecx, esi, edi? Let's use [rbp + 0..12]
    mov [rbp + 0], rcx              ; save rk offset
    mov rcx, [rbp + 0]

    ; t0 -> ebx
    AES_TROUND_COL ebx, r8, r9d, r10d, r11d, r14, [r12 + aegis_aes128_ctx.rk + rcx + 0]
    mov [rbp + 4], ebx

    ; t1 -> esi
    AES_TROUND_COL esi, r9, r10d, r11d, r8d, r14, [r12 + aegis_aes128_ctx.rk + rcx + 4]
    mov [rbp + 8], esi

    ; t2 -> edi
    AES_TROUND_COL edi, r10, r11d, r8d, r9d, r14, [r12 + aegis_aes128_ctx.rk + rcx + 8]
    mov [rbp + 12], edi

    ; t3 -> ebx
    AES_TROUND_COL ebx, r11, r8d, r9d, r10d, r14, [r12 + aegis_aes128_ctx.rk + rcx + 12]

    mov r8d,  [rbp + 4]
    mov r9d,  [rbp + 8]
    mov r10d, [rbp + 12]
    mov r11d, ebx
    add rsp, 8
    pop r12

    inc r15d
    cmp r15d, AES128_ROUNDS
    jl .round_loop

    ; Round 10 (final round: SubBytes + ShiftRows + AddRoundKey, NO MixColumns)
    lea r14, [rel _aes_sbox]

    ; col 0: (s0.b0, s1.b1, s2.b2, s3.b3)
    movzx edx, r8b
    movzx eax, byte [r14 + rdx]
    mov ecx, r9d
    shr ecx, 8
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 8
    or eax, ecx
    mov ecx, r10d
    shr ecx, 16
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 16
    or eax, ecx
    mov ecx, r11d
    shr ecx, 24
    movzx ecx, byte [r14 + rcx]
    shl ecx, 24
    or eax, ecx
    xor eax, [r12 + aegis_aes128_ctx.rk + 160]
    mov [r13 + 0], eax

    ; col 1: (s1.b0, s2.b1, s3.b2, s0.b3)
    movzx edx, r9b
    movzx eax, byte [r14 + rdx]
    mov ecx, r10d
    shr ecx, 8
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 8
    or eax, ecx
    mov ecx, r11d
    shr ecx, 16
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 16
    or eax, ecx
    mov ecx, r8d
    shr ecx, 24
    movzx ecx, byte [r14 + rcx]
    shl ecx, 24
    or eax, ecx
    xor eax, [r12 + aegis_aes128_ctx.rk + 164]
    mov [r13 + 4], eax

    ; col 2: (s2.b0, s3.b1, s0.b2, s1.b3)
    movzx edx, r10b
    movzx eax, byte [r14 + rdx]
    mov ecx, r11d
    shr ecx, 8
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 8
    or eax, ecx
    mov ecx, r8d
    shr ecx, 16
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 16
    or eax, ecx
    mov ecx, r9d
    shr ecx, 24
    movzx ecx, byte [r14 + rcx]
    shl ecx, 24
    or eax, ecx
    xor eax, [r12 + aegis_aes128_ctx.rk + 168]
    mov [r13 + 8], eax

    ; col 3: (s3.b0, s0.b1, s1.b2, s2.b3)
    movzx edx, r11b
    movzx eax, byte [r14 + rdx]
    mov ecx, r8d
    shr ecx, 8
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 8
    or eax, ecx
    mov ecx, r9d
    shr ecx, 16
    movzx edx, cl
    movzx ecx, byte [r14 + rdx]
    shl ecx, 16
    or eax, ecx
    mov ecx, r10d
    shr ecx, 24
    movzx ecx, byte [r14 + rcx]
    shl ecx, 24
    or eax, ecx
    xor eax, [r12 + aegis_aes128_ctx.rk + 172]
    mov [r13 + 12], eax

    ; Zeroize intermediate state
    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0

    xor eax, eax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16

; ============================================================================
; _aes_xtime_4(eax=col_dword) -> eax = xtime applied to each byte in dword
; ----------------------------------------------------------------------------
; SWAR branchless xtime across 4 packed bytes in a 32-bit word:
;   hi_bits = w & 0x80808080
;   w_shl   = (w & 0x7F7F7F7F) << 1
;   mask    = (hi_bits >> 7) * 0x1B
;   return  w_shl ^ mask
; ============================================================================
_aes_xtime_4:
    mov ecx, eax
    and ecx, 0x80808080
    shr ecx, 7
    imul ecx, ecx, 0x1b             ; 0x1B in each byte where MSB was 1
    and eax, 0x7f7f7f7f
    shl eax, 1
    xor eax, ecx
    ret

; ============================================================================
; aes128_encrypt_block_ct(rdi=ctx*, rsi=in16*, rdx=out16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Constant-time AES-128 block encryption using algebraic S-box
;             (aes128_sbox_ct_byte) and SWAR MixColumns with zero secret-
;             dependent memory lookups.
; Inputs    : rdi = const aegis_aes128_ctx* ctx
;             rsi = const uint8_t in[16]
;             rdx = uint8_t out[16]
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; Stack     : FN_PROLOGUE 32 ([rbp+0..15] = state, [rbp+16..31] = scratch).
; ============================================================================
aes128_encrypt_block_ct:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    mov eax, [rdi + aegis_aes128_ctx.flags]
    test eax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    mov r12, rdi                    ; ctx*
    mov r13, rdx                    ; out16*

    ; Load input ^ rk[0] into [rbp + 0..15]
    mov rax, [rsi + 0]
    xor rax, [r12 + aegis_aes128_ctx.rk + 0]
    mov [rbp + 0], rax
    mov rax, [rsi + 8]
    xor rax, [r12 + aegis_aes128_ctx.rk + 8]
    mov [rbp + 8], rax

    mov r14d, 1                     ; round 1..10

.ct_round:
    ; 1. SubBytes on all 16 bytes via aes128_sbox_ct_byte
    xor r15d, r15d
.sub_loop:
    movzx edi, byte [rbp + r15]
    call aes128_sbox_ct_byte
    mov [rbp + r15], al
    inc r15d
    cmp r15d, 16
    jl .sub_loop

    ; 2. ShiftRows on [rbp + 0..15]
    ; Row 1 (indices 1, 5, 9, 13): rotate left 1
    mov al, [rbp + 1]
    mov cl, [rbp + 5]
    mov [rbp + 1], cl
    mov cl, [rbp + 9]
    mov [rbp + 5], cl
    mov cl, [rbp + 13]
    mov [rbp + 9], cl
    mov [rbp + 13], al

    ; Row 2 (indices 2, 6, 10, 14): swap (2,10) and (6,14)
    mov al, [rbp + 2]
    mov cl, [rbp + 10]
    mov [rbp + 2], cl
    mov [rbp + 10], al
    mov al, [rbp + 6]
    mov cl, [rbp + 14]
    mov [rbp + 6], cl
    mov [rbp + 14], al

    ; Row 3 (indices 3, 7, 11, 15): rotate right 1
    mov al, [rbp + 15]
    mov cl, [rbp + 11]
    mov [rbp + 15], cl
    mov cl, [rbp + 7]
    mov [rbp + 11], cl
    mov cl, [rbp + 3]
    mov [rbp + 7], cl
    mov [rbp + 3], al

    ; 3. MixColumns (rounds 1..9 only)
    cmp r14d, AES128_ROUNDS
    je .add_rk

    xor r15d, r15d
.mix_col:
    mov edx, [rbp + r15*4]          ; w = [b0, b1, b2, b3]
    ; t = b0 ^ b1 ^ b2 ^ b3 (replicated or shifted)
    mov eax, edx
    ror eax, 8
    xor eax, edx
    mov ecx, edx
    ror ecx, 16
    xor eax, ecx
    mov ecx, edx
    ror ecx, 24
    xor eax, ecx                    ; each byte of eax = b0^b1^b2^b3
    mov ebx, eax                    ; ebx = all_xor

    ; For each byte i: out_i = w_i ^ all_xor ^ xtime(w_i ^ w_{(i+1)%4})
    mov eax, edx
    ror eax, 8
    xor eax, edx                    ; w_i ^ w_{i+1}
    call _aes_xtime_4
    xor eax, edx
    xor eax, ebx
    mov [rbp + r15*4], eax

    inc r15d
    cmp r15d, 4
    jl .mix_col

.add_rk:
    mov rcx, r14
    shl rcx, 4
    mov rax, [rbp + 0]
    xor rax, [r12 + aegis_aes128_ctx.rk + rcx + 0]
    mov [rbp + 0], rax
    mov rax, [rbp + 8]
    xor rax, [r12 + aegis_aes128_ctx.rk + rcx + 8]
    mov [rbp + 8], rax

    inc r14d
    cmp r14d, AES128_ROUNDS
    jle .ct_round

    ; Write ciphertext block and scrub stack
    mov rax, [rbp + 0]
    mov [r13 + 0], rax
    mov rax, [rbp + 8]
    mov [r13 + 8], rax

    mov rdi, rbp
    mov rsi, 32
    call aegis_zeroize

    xor eax, eax
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 32

; ============================================================================
; aes128_inc32(rdi=ctr16*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : NIST SP 800-38D inc32(X): increment the rightmost 32 bits of a
;             16-byte counter block in big-endian byte order, modulo 2^32.
; Inputs    : rdi = uint8_t ctr[16] (in/out).
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax.
; Stack     : Leaf function, no frame.
; ============================================================================
aes128_inc32:
    test rdi, rdi
    jz .inval
    mov eax, [rdi + 12]
    bswap eax
    inc eax
    bswap eax
    mov [rdi + 12], eax
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; _aes128_ctr_xor_impl(rdi=ctx*, rsi=icb16*, rdx=in_ptr*, rcx=out_ptr*,
;                      r8=len, r9d=use_ct) -> rax = status
; ----------------------------------------------------------------------------
; Internal shared GCTR implementation supporting both fast and constant-time
; block encryption.
; ============================================================================
_aes128_ctr_xor_impl:
    FN_PROLOGUE 48                  ; [rbp+0..15]=ctr, [rbp+16..31]=ek, [rbp+32]=use_ct
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov eax, [rdi + aegis_aes128_ctx.flags]
    test eax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    test r8, r8
    jz .ok
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rdx                    ; in_ptr
    mov r14, rcx                    ; out_ptr
    mov r15, r8                     ; remaining len
    mov [rbp + 32], r9d             ; use_ct flag

    ; Copy initial counter block to [rbp + 0..15]
    mov rax, [rsi + 0]
    mov [rbp + 0], rax
    mov rax, [rsi + 8]
    mov [rbp + 8], rax

.ctr_loop:
    cmp r15, AES128_BLOCK_LEN
    jb .tail

    mov rdi, r12
    mov rsi, rbp                    ; ctr16
    lea rdx, [rbp + 16]             ; ek16
    cmp dword [rbp + 32], 0
    jne .call_ct_blk
    call aes128_encrypt_block
    jmp .xor_full
.call_ct_blk:
    call aes128_encrypt_block_ct
.xor_full:
    test rax, rax
    jnz .scrub_err

    mov rax, [r13 + 0]
    xor rax, [rbp + 16]
    mov [r14 + 0], rax
    mov rax, [r13 + 8]
    xor rax, [rbp + 24]
    mov [r14 + 8], rax

    mov rdi, rbp
    call aes128_inc32

    add r13, AES128_BLOCK_LEN
    add r14, AES128_BLOCK_LEN
    sub r15, AES128_BLOCK_LEN
    jnz .ctr_loop
    jmp .scrub_ok

.tail:
    test r15, r15
    jz .scrub_ok

    mov rdi, r12
    mov rsi, rbp
    lea rdx, [rbp + 16]
    cmp dword [rbp + 32], 0
    jne .call_ct_tail
    call aes128_encrypt_block
    jmp .xor_tail
.call_ct_tail:
    call aes128_encrypt_block_ct
.xor_tail:
    test rax, rax
    jnz .scrub_err

    xor ecx, ecx
.tail_byte:
    cmp rcx, r15
    jae .scrub_ok
    mov al, [r13 + rcx]
    xor al, [rbp + 16 + rcx]
    mov [r14 + rcx], al
    inc rcx
    jmp .tail_byte

.scrub_ok:
    mov rdi, rbp
    mov rsi, 48
    call aegis_zeroize
.ok:
    xor eax, eax
    FN_EPILOGUE 48

.scrub_err:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 48
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 48

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 48
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 48

; ============================================================================
; aes128_ctr_xor(rdi=ctx*, rsi=icb16*, rdx=in*, rcx=out*, r8=len) -> status
; aes128_ctr_xor_ct(rdi=ctx*, rsi=icb16*, rdx=in*, rcx=out*, r8=len) -> status
; ----------------------------------------------------------------------------
; Purpose   : NIST SP 800-38D GCTR stream XOR using inc32 counter increments.
; ============================================================================
aes128_ctr_xor:
    xor r9d, r9d
    jmp _aes128_ctr_xor_impl

aes128_ctr_xor_ct:
    mov r9d, 1
    jmp _aes128_ctr_xor_impl

; ============================================================================
; aes128_ctx_zeroize(rdi=ctx*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Zeroize an aegis_aes128_ctx struct.
; Inputs    : rdi = aegis_aes128_ctx* ctx.
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; ============================================================================
aes128_ctx_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_AES128_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
