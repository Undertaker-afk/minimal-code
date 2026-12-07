; ============================================================================
; src/ws_compress/ws_compress.inc — RFC 1951 / RFC 7692 Constants & Structs
; ============================================================================
; Module: ws_compress (Worker w8)
; ISA:    x86-64 + SSE2 baseline, NASM syntax
; ABI:    Canonical System V AMD64 internal calls (core/abi.inc)
; ============================================================================
%ifndef AEGIS_WS_COMPRESS_INC
%define AEGIS_WS_COMPRESS_INC

; ----------------------------------------------------------------------------
; RFC 1951 DEFLATE Constants
; ----------------------------------------------------------------------------
%define WS_DEFLATE_BTYPE_STORED         0
%define WS_DEFLATE_BTYPE_FIXED          1
%define WS_DEFLATE_BTYPE_DYNAMIC        2
%define WS_DEFLATE_BTYPE_RESERVED       3

%define WS_DEFLATE_MAX_BITS             15
%define WS_DEFLATE_CLEN_MAX_BITS        7
%define WS_DEFLATE_FAST_BITS            9
%define WS_DEFLATE_FAST_SIZE            (1 << WS_DEFLATE_FAST_BITS)
%define WS_DEFLATE_FAST_MASK            (WS_DEFLATE_FAST_SIZE - 1)

%define WS_DEFLATE_MAX_LITLENS          288
%define WS_DEFLATE_MAX_DISTS            32
%define WS_DEFLATE_MAX_CLENS            19
%define WS_DEFLATE_EOB_SYM              256
%define WS_DEFLATE_MIN_MATCH            3
%define WS_DEFLATE_MAX_MATCH            258

%define WS_DEFLATE_MIN_WINDOW_BITS      8
%define WS_DEFLATE_MAX_WINDOW_BITS      15
%define WS_DEFLATE_WINDOW_SIZE          32768
%define WS_DEFLATE_WINDOW_MASK          (WS_DEFLATE_WINDOW_SIZE - 1)

; Hash-chain LZ77 parameters
%define WS_DEFLATE_HASH_BITS            15
%define WS_DEFLATE_HASH_SIZE            (1 << WS_DEFLATE_HASH_BITS)
%define WS_DEFLATE_HASH_MASK            (WS_DEFLATE_HASH_SIZE - 1)
%define WS_DEFLATE_NIL_POS              0xFFFFFFFF
%define WS_DEFLATE_LZ_CAP               16384

; Flush modes (zlib-compatible)
%define WS_NO_FLUSH                     0
%define WS_SYNC_FLUSH                   2
%define WS_FINISH                       4

; Default safety limits
%define WS_DEFAULT_MAX_DECOMP_SIZE      (16 * 1024 * 1024)
%define WS_DEFAULT_MIN_COMPRESS_BYTES   64

; ----------------------------------------------------------------------------
; Inflate State Machine States
; ----------------------------------------------------------------------------
%define WS_INF_BLOCK_HDR                0   ; Reading 3-bit BFINAL + BTYPE
%define WS_INF_STORED_LEN               1   ; Aligning + reading 32-bit LEN/NLEN
%define WS_INF_STORED_DATA              2   ; Copying stored literal bytes
%define WS_INF_DYN_HDR                  3   ; Reading 14-bit HLIT/HDIST/HCLEN
%define WS_INF_DYN_CLENS                4   ; Reading (HCLEN+4)*3 code-len bits
%define WS_INF_DYN_TREE_SYM             5   ; Decoding code-len Huffman symbol
%define WS_INF_DYN_TREE_EXTRA           6   ; Reading extra bits for RLE 16/17/18
%define WS_INF_SYMBOL                   7   ; Decoding lit/len Huffman symbol
%define WS_INF_LEN_EXTRA                8   ; Reading extra bits for match length
%define WS_INF_DIST_SYM                 9   ; Decoding distance Huffman symbol
%define WS_INF_DIST_EXTRA               10  ; Reading extra bits for distance
%define WS_INF_COPY_MATCH               11  ; Copying match from sliding window
%define WS_INF_DONE                     12  ; BFINAL block finished
%define WS_INF_ERROR                    13  ; Sticky error state

; ----------------------------------------------------------------------------
; PMCE (RFC 7692 permessage-deflate) Constants & Flags
; ----------------------------------------------------------------------------
%define WS_PMCE_FLAG_OWN_INF            0x01
%define WS_PMCE_FLAG_OWN_DEF            0x02
%define WS_PMCE_FLAG_IN_ACTIVE          0x04

; ----------------------------------------------------------------------------
; ws_bit_reader (32 bytes) — Streaming LSB-first bit reader
; ----------------------------------------------------------------------------
struc ws_bit_reader
    .in_ptr:    resq 1      ; Current chunk base pointer
    .in_len:    resq 1      ; Current chunk total length in bytes
    .in_pos:    resq 1      ; Current byte read offset [0, in_len]
    .bit_buf:   resq 1      ; LSB-first 64-bit bit accumulator
    .bit_cnt:   resd 1      ; Valid bits currently in bit_buf [0, 64]
    .pad0:      resd 1      ; Alignment padding
endstruc
%define WS_BIT_READER_SIZE 40

; ----------------------------------------------------------------------------
; ws_bit_writer (32 bytes) — Streaming LSB-first bit writer
; ----------------------------------------------------------------------------
struc ws_bit_writer
    .out_ptr:   resq 1      ; Output buffer base pointer
    .out_cap:   resq 1      ; Output buffer capacity in bytes
    .out_pos:   resq 1      ; Bytes written so far [0, out_cap]
    .bit_buf:   resq 1      ; LSB-first 64-bit pending bit accumulator
    .bit_cnt:   resd 1      ; Pending bits in bit_buf [0, 63]
    .pad0:      resd 1      ; Alignment padding
endstruc
%define WS_BIT_WRITER_SIZE 40

; ----------------------------------------------------------------------------
; huff_table (2656 bytes) — Canonical Huffman decoder table + 9-bit fast LUT
;   fast_lut[idx] entry layout (32-bit):
;     bits 0..15  : decoded symbol (0..287)
;     bits 16..23 : bit length (1..9), 0 if invalid or length > 9
;     bits 24..31 : reserved (0)
; ----------------------------------------------------------------------------
struc huff_table
    .counts:    resw 16     ; 32B: count of codes of each bit length (0..15)
    .symbols:   resw 288    ; 576B: symbols sorted by (code_len, symbol)
    .fast_lut:  resd 512    ; 2048B: direct lookup for codes <= 9 bits
endstruc
%define WS_HUFF_TABLE_SIZE 2656

; ----------------------------------------------------------------------------
; ws_inflate_ctx (41,152 bytes) — Streaming RFC 1951 inflate state
; ----------------------------------------------------------------------------
struc ws_inflate_ctx
    .br:                    resb WS_BIT_READER_SIZE ; +0    (40B)
    .state:                 resd 1                  ; +40   FSM state
    .bfinal:                resd 1                  ; +44   1 if final block
    .btype:                 resd 1                  ; +48   0=stored,1=fixed,2=dyn
    .stored_len:            resd 1                  ; +52   remaining stored bytes
    .hlit:                  resd 1                  ; +56   257..286
    .hdist:                 resd 1                  ; +60   1..32
    .hclen:                 resd 1                  ; +64   4..19
    .dyn_idx:               resd 1                  ; +68   current index in clen/tree
    .rle_sym:               resd 1                  ; +72   saved RLE symbol (16/17/18)
    .rle_prev:              resd 1                  ; +76   previous code length for RLE 16
    .match_len:             resd 1                  ; +80   remaining match length
    .match_dist:            resd 1                  ; +84   match distance [1..32768]
    .len_sym:               resd 1                  ; +88   saved lit/len symbol [257..285]
    .dist_sym:              resd 1                  ; +92   saved dist symbol [0..29]
    .max_window_bits:       resd 1                  ; +96   8..15 (default 15)
    .window_mask:           resd 1                  ; +100  (1 << max_window_bits) - 1
    .win_pos:               resq 1                  ; +104  current write index in window
    .total_out:             resq 1                  ; +112  total decompressed bytes
    .max_decompressed_size: resq 1                  ; +120  zip-bomb limit
    .last_err:              resq 1                  ; +128  sticky error code if WS_INF_ERROR
    .code_lens:             resb 320                ; +136  lit/len + dist code lengths
    .clen_lens:             resb 20                 ; +456  code-length alphabet lengths
    .pad1:                  resb 4                  ; +476  align to 16 (480)
    .clen_table:            resb WS_HUFF_TABLE_SIZE ; +480  (2656B)
    .lit_table:             resb WS_HUFF_TABLE_SIZE ; +3136 (2656B)
    .dist_table:            resb WS_HUFF_TABLE_SIZE ; +5792 (2656B)
    .window:                resb 32768              ; +8448 (32768B)
endstruc
%define WS_INFLATE_CTX_SIZE 41216

; ----------------------------------------------------------------------------
; ws_deflate_ctx — Streaming RFC 1951 deflate state with hash-chain LZ77
; ----------------------------------------------------------------------------
struc ws_deflate_ctx
    .bw:                resb WS_BIT_WRITER_SIZE     ; +0    (40B)
    .level:             resd 1                      ; +40   0..9 (default 6)
    .max_chain:         resd 1                      ; +44   max hash-chain steps
    .good_match:        resd 1                      ; +48   reduce chain if match >= good
    .nice_match:        resd 1                      ; +52   stop search if match >= nice
    .max_window_bits:   resd 1                      ; +56   8..15 (default 15)
    .window_mask:       resd 1                      ; +60   (1 << max_window_bits) - 1
    .win_size:          resd 1                      ; +64   1 << max_window_bits
    .str_start:         resd 1                      ; +68   current position in window [0..2*W)
    .lookahead:         resd 1                      ; +72   valid bytes ahead of str_start
    .block_start:       resd 1                      ; +76   start of current uncompressed block
    .prev_avail:        resd 1                      ; +80   lazy match pending flag
    .prev_len:          resd 1                      ; +84   lazy match length
    .prev_dist:         resd 1                      ; +88   lazy match distance
    .lz_count:          resd 1                      ; +92   number of buffered LZ77 tokens
    .total_in:          resq 1                      ; +96   total bytes fed
    .total_out:         resq 1                      ; +104  total compressed bytes emitted
    .lit_freqs:         resd 288                    ; +112  (1152B)
    .dist_freqs:        resd 32                     ; +1264 (128B)
    .clen_freqs:        resd 20                     ; +1392 (80B)
    .lit_codes:         resw 288                    ; +1472 (576B)
    .lit_lens:          resb 288                    ; +2048 (288B)
    .dist_codes:        resw 32                     ; +2336 (64B)
    .dist_lens:         resb 32                     ; +2400 (32B)
    .clen_codes:        resw 20                     ; +2432 (40B)
    .clen_lens:         resb 20                     ; +2472 (20B)
    .pad1:              resb 4                      ; +2492 (4B) -> 2496
    .lz_lits:           resw WS_DEFLATE_LZ_CAP      ; +2496 (32768B)
    .lz_dists:          resw WS_DEFLATE_LZ_CAP      ; +35264 (32768B)
    .window:            resb (2 * WS_DEFLATE_WINDOW_SIZE) ; +68032 (65536B)
    .head:              resd WS_DEFLATE_HASH_SIZE   ; +133568 (131072B)
    .prev:              resd WS_DEFLATE_WINDOW_SIZE ; +264640 (131072B)
endstruc
%define WS_DEFLATE_CTX_SIZE 395712

; ----------------------------------------------------------------------------
; pmce_cfg (32 bytes) — RFC 7692 permessage-deflate negotiated parameters
; ----------------------------------------------------------------------------
struc pmce_cfg
    .client_no_context_takeover:    resd 1  ; +0
    .server_no_context_takeover:    resd 1  ; +4
    .client_max_window_bits:        resd 1  ; +8  (8..15, default 15)
    .server_max_window_bits:        resd 1  ; +12 (8..15, default 15)
    .min_compress_bytes:            resd 1  ; +16 (default 64)
    .is_server:                     resd 1  ; +20 (1=server, 0=client)
    .max_decompressed_size:         resq 1  ; +24 (default 16 MiB)
endstruc
%define WS_PMCE_CFG_SIZE 32

; ----------------------------------------------------------------------------
; pmce_ctx (64 bytes) — RFC 7692 permessage-deflate session context
; ----------------------------------------------------------------------------
struc pmce_ctx
    .cfg:       resb WS_PMCE_CFG_SIZE       ; +0  (32B)
    .inf:       resq 1                      ; +32 ws_inflate_ctx*
    .def:       resq 1                      ; +40 ws_deflate_ctx*
    .flags:     resq 1                      ; +48 WS_PMCE_FLAG_*
    .pad0:      resq 1                      ; +56
endstruc
%define WS_PMCE_CTX_SIZE 64

%endif
