; ============================================================================
; src/ws_compress/deflate_crc.asm — IEEE CRC32 & RFC 1950 Adler-32 Helpers
; ============================================================================
; Provides standard checksum primitives for gzip/zlib framing and integrity
; verification:
;   - IEEE 802.3 CRC32 (polynomial 0xEDB88320, reflected)
;   - RFC 1950 Adler-32 (modulo 65521 with NMAX=5552 deferred reduction)
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"

%define ADLER_BASE 65521
%define ADLER_NMAX 5552

section .rodata
align 16
ws_crc32_table:
    dd 0x00000000, 0x77073096, 0xEE0E612C, 0x990951BA
    dd 0x076DC419, 0x706AF48F, 0xE963A535, 0x9E6495A3
    dd 0x0EDB8832, 0x79DCB8A4, 0xE0D5E91E, 0x97D2D988
    dd 0x09B64C2B, 0x7EB17CBD, 0xE7B82D07, 0x90BF1D91
    dd 0x1DB71064, 0x6AB020F2, 0xF3B97148, 0x84BE41DE
    dd 0x1ADAD47D, 0x6DDDE4EB, 0xF4D4B551, 0x83D385C7
    dd 0x136C9856, 0x646BA8C0, 0xFD62F97A, 0x8A65C9EC
    dd 0x14015C4F, 0x63066CD9, 0xFA0F3D63, 0x8D080DF5
    dd 0x3B6E20C8, 0x4C69105E, 0xD56041E4, 0xA2677172
    dd 0x3C03E4D1, 0x4B04D447, 0xD20D85FD, 0xA50AB56B
    dd 0x35B5A8FA, 0x42B2986C, 0xDBBBC9D6, 0xACBCF940
    dd 0x32D86CE3, 0x45DF5C75, 0xDCD60DCF, 0xABD13D59
    dd 0x26D930AC, 0x51DE003A, 0xC8D75180, 0xBFD06116
    dd 0x21B4F4B5, 0x56B3C423, 0xCFBA9599, 0xB8BDA50F
    dd 0x2802B89E, 0x5F058808, 0xC60CD9B2, 0xB10BE924
    dd 0x2F6F7C87, 0x58684C11, 0xC1611DAB, 0xB6662D3D
    dd 0x76DC4190, 0x01DB7106, 0x98D220BC, 0xEFD5102A
    dd 0x71B18589, 0x06B6B51F, 0x9FBFE4A5, 0xE8B8D433
    dd 0x7807C9A2, 0x0F00F934, 0x9609A88E, 0xE10E9818
    dd 0x7F6A0DBB, 0x086D3D2D, 0x91646C97, 0xE6635C01
    dd 0x6B6B51F4, 0x1C6C6162, 0x856530D8, 0xF262004E
    dd 0x6C0695ED, 0x1B01A57B, 0x8208F4C1, 0xF50FC457
    dd 0x65B0D9C6, 0x12B7E950, 0x8BBEB8EA, 0xFCB9887C
    dd 0x62DD1DDF, 0x15DA2D49, 0x8CD37CF3, 0xFBD44C65
    dd 0x4DB26158, 0x3AB551CE, 0xA3BC0074, 0xD4BB30E2
    dd 0x4ADFA541, 0x3DD895D7, 0xA4D1C46D, 0xD3D6F4FB
    dd 0x4369E96A, 0x346ED9FC, 0xAD678846, 0xDA60B8D0
    dd 0x44042D73, 0x33031DE5, 0xAA0A4C5F, 0xDD0D7CC9
    dd 0x5005713C, 0x270241AA, 0xBE0B1010, 0xC90C2086
    dd 0x5768B525, 0x206F85B3, 0xB966D409, 0xCE61E49F
    dd 0x5EDEF90E, 0x29D9C998, 0xB0D09822, 0xC7D7A8B4
    dd 0x59B33D17, 0x2EB40D81, 0xB7BD5C3B, 0xC0BA6CAD
    dd 0xEDB88320, 0x9ABFB3B6, 0x03B6E20C, 0x74B1D29A
    dd 0xEAD54739, 0x9DD277AF, 0x04DB2615, 0x73DC1683
    dd 0xE3630B12, 0x94643B84, 0x0D6D6A3E, 0x7A6A5AA8
    dd 0xE40ECF0B, 0x9309FF9D, 0x0A00AE27, 0x7D079EB1
    dd 0xF00F9344, 0x8708A3D2, 0x1E01F268, 0x6906C2FE
    dd 0xF762575D, 0x806567CB, 0x196C3671, 0x6E6B06E7
    dd 0xFED41B76, 0x89D32BE0, 0x10DA7A5A, 0x67DD4ACC
    dd 0xF9B9DF6F, 0x8EBEEFF9, 0x17B7BE43, 0x60B08ED5
    dd 0xD6D6A3E8, 0xA1D1937E, 0x38D8C2C4, 0x4FDFF252
    dd 0xD1BB67F1, 0xA6BC5767, 0x3FB506DD, 0x48B2364B
    dd 0xD80D2BDA, 0xAF0A1B4C, 0x36034AF6, 0x41047A60
    dd 0xDF60EFC3, 0xA867DF55, 0x316E8EEF, 0x4669BE79
    dd 0xCB61B38C, 0xBC66831A, 0x256FD2A0, 0x5268E236
    dd 0xCC0C7795, 0xBB0B4703, 0x220216B9, 0x5505262F
    dd 0xC5BA3BBE, 0xB2BD0B28, 0x2BB45A92, 0x5CB36A04
    dd 0xC2D7FFA7, 0xB5D0CF31, 0x2CD99E8B, 0x5BDEAE1D
    dd 0x9B64C2B0, 0xEC63F226, 0x756AA39C, 0x026D930A
    dd 0x9C0906A9, 0xEB0E363F, 0x72076785, 0x05005713
    dd 0x95BF4A82, 0xE2B87A14, 0x7BB12BAE, 0x0CB61B38
    dd 0x92D28E9B, 0xE5D5BE0D, 0x7CDCEFB7, 0x0BDBDF21
    dd 0x86D3D2D4, 0xF1D4E242, 0x68DDB3F8, 0x1FDA836E
    dd 0x81BE16CD, 0xF6B9265B, 0x6FB077E1, 0x18B74777
    dd 0x88085AE6, 0xFF0F6A70, 0x66063BCA, 0x11010B5C
    dd 0x8F659EFF, 0xF862AE69, 0x616BFFD3, 0x166CCF45
    dd 0xA00AE278, 0xD70DD2EE, 0x4E048354, 0x3903B3C2
    dd 0xA7672661, 0xD06016F7, 0x4969474D, 0x3E6E77DB
    dd 0xAED16A4A, 0xD9D65ADC, 0x40DF0B66, 0x37D83BF0
    dd 0xA9BCAE53, 0xDEBB9EC5, 0x47B2CF7F, 0x30B5FFE9
    dd 0xBDBDF21C, 0xCABAC28A, 0x53B39330, 0x24B4A3A6
    dd 0xBAD03605, 0xCDD70693, 0x54DE5729, 0x23D967BF
    dd 0xB3667A2E, 0xC4614AB8, 0x5D681B02, 0x2A6F2B94
    dd 0xB40BBE37, 0xC30C8EA1, 0x5A05DF1B, 0x2D02EF8D

section .text
global ws_crc32_init
global ws_crc32_update
global ws_crc32_final
global ws_crc32
global ws_adler32_init
global ws_adler32_update
global ws_adler32

; ----------------------------------------------------------------------------
; ws_crc32_init() -> rax = initial CRC32 state (0xFFFFFFFF)
; Purpose : Initialize streaming CRC32 accumulator.
; Inputs  : none
; Return  : rax = 0xFFFFFFFF
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_crc32_init:
    mov eax, 0xFFFFFFFF
    ret

; ----------------------------------------------------------------------------
; ws_crc32_update(rdi=crc_state, rsi=data_ptr, rdx=len) -> rax = new crc_state
; Purpose : Feed bytes into streaming IEEE CRC32 accumulator.
; Inputs  : edi = current crc state, rsi = data pointer, rdx = byte count
; Return  : eax = updated crc state (zero-extended to rax)
; Clobbers: rcx, rdx, r8, r9, r10
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_crc32_update:
    mov eax, edi
    test rsi, rsi
    jz .done
    test rdx, rdx
    jz .done

    lea r8, [rel ws_crc32_table]
    mov r9, rdx
    shr r9, 2                   ; unrolled 4x loop
    jz .tail

.loop4:
    movzx ecx, byte [rsi]
    xor cl, al
    shr eax, 8
    xor eax, [r8 + rcx * 4]

    movzx ecx, byte [rsi + 1]
    xor cl, al
    shr eax, 8
    xor eax, [r8 + rcx * 4]

    movzx ecx, byte [rsi + 2]
    xor cl, al
    shr eax, 8
    xor eax, [r8 + rcx * 4]

    movzx ecx, byte [rsi + 3]
    xor cl, al
    shr eax, 8
    xor eax, [r8 + rcx * 4]

    add rsi, 4
    dec r9
    jnz .loop4

.tail:
    and rdx, 3
    jz .done
.tail_loop:
    movzx ecx, byte [rsi]
    xor cl, al
    shr eax, 8
    xor eax, [r8 + rcx * 4]
    inc rsi
    dec rdx
    jnz .tail_loop

.done:
    ret

; ----------------------------------------------------------------------------
; ws_crc32_final(rdi=crc_state) -> rax = finalized CRC32
; Purpose : Finalize CRC32 by inverting all bits.
; Inputs  : edi = crc state
; Return  : eax = finalized CRC32 (zero-extended to rax)
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_crc32_final:
    mov eax, edi
    xor eax, 0xFFFFFFFF
    ret

; ----------------------------------------------------------------------------
; ws_crc32(rdi=data_ptr, rsi=len) -> rax = CRC32
; Purpose : One-shot IEEE CRC32 calculation over a buffer.
; Inputs  : rdi = data pointer, rsi = length in bytes
; Return  : eax = CRC32 (zero-extended to rax)
; Clobbers: rcx, rdx, r8, r9, r10
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_crc32:
    FN_PROLOGUE 0
    mov rdx, rsi
    mov rsi, rdi
    mov edi, 0xFFFFFFFF
    call ws_crc32_update
    xor eax, 0xFFFFFFFF
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_adler32_init() -> rax = initial Adler-32 state (1)
; Purpose : Initialize streaming Adler-32 checksum.
; Inputs  : none
; Return  : rax = 1
; Clobbers: none
; Stack   : leaf (0 bytes)
; ----------------------------------------------------------------------------
ws_adler32_init:
    mov eax, 1
    ret

; ----------------------------------------------------------------------------
; ws_adler32_update(rdi=adler, rsi=data_ptr, rdx=len) -> rax = new adler
; Purpose : Feed bytes into streaming RFC 1950 Adler-32 checksum.
;           Uses NMAX = 5552 deferred modulo 65521.
; Inputs  : edi = current adler32, rsi = data pointer, rdx = length
; Return  : eax = updated adler32 (zero-extended to rax)
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_adler32_update:
    FN_PROLOGUE 0
    mov eax, edi
    test rsi, rsi
    jz .done
    test rdx, rdx
    jz .done

    ; s1 = adler & 0xFFFF, s2 = (adler >> 16) & 0xFFFF
    mov r8d, eax
    and r8d, 0xFFFF             ; r8d = s1
    mov r9d, eax
    shr r9d, 16                 ; r9d = s2
    mov r10d, ADLER_BASE        ; divisor 65521

.chunk_loop:
    test rdx, rdx
    jz .combine
    mov rcx, rdx
    cmp rcx, ADLER_NMAX
    jbe .chunk_len_ok
    mov rcx, ADLER_NMAX
.chunk_len_ok:
    sub rdx, rcx

.byte_loop:
    movzx r11d, byte [rsi]
    add r8d, r11d
    add r9d, r8d
    inc rsi
    dec rcx
    jnz .byte_loop

    ; s1 %= 65521
    push rdx
    xor edx, edx
    mov eax, r8d
    div r10d
    mov r8d, edx

    ; s2 %= 65521
    xor edx, edx
    mov eax, r9d
    div r10d
    mov r9d, edx
    pop rdx
    jmp .chunk_loop

.combine:
    shl r9d, 16
    or r9d, r8d
    mov eax, r9d

.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_adler32(rdi=data_ptr, rsi=len) -> rax = Adler-32
; Purpose : One-shot RFC 1950 Adler-32 calculation over a buffer.
; Inputs  : rdi = data pointer, rsi = length in bytes
; Return  : eax = Adler-32 (zero-extended to rax)
; Clobbers: rcx, rdx, r8, r9, r10, r11
; Stack   : 0 (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
ws_adler32:
    FN_PROLOGUE 0
    mov rdx, rsi
    mov rsi, rdi
    mov edi, 1
    call ws_adler32_update
    FN_EPILOGUE 0
