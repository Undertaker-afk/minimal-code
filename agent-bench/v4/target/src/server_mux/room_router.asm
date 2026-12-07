; ============================================================================
; src/server_mux/room_router.asm — FNV-1a room table, pub/sub & relay bridge
; ============================================================================
; Named rooms live in a fixed pool (mux_ctx.rooms) and are indexed by a
; 64-bucket FNV-1a hash table with collision chains (room.next_chain).
; Each room keeps a dense array of subscriber conn_ids (swap-remove on leave);
; each connection mirrors its memberships in room_indices[] and room_bitmask.
;
;   subscribe / unsubscribe     ACL-gated, idempotent, bounded on both sides
;   unicast                     one frame to one connection (isolated BP)
;   broadcast                   one frame to every subscriber (optional
;                               exclude-sender); slow subscribers are isolated
;   bridge pair / relay         1:1 relay pairing used by the reencrypt path
;
; All exports follow the System V AMD64 convention; callee-saved registers
; (rbx, rbp, r12..r15) are always preserved.
; ============================================================================
default rel

%include "server_mux.inc"

extern mux_validate_ctx
extern mux_now_ns
extern mux_session_lookup
extern mux_bucket_init
extern mux_bp_enqueue_frame
extern mux_bp_enqueue_raw
extern mux_bp_evict_slow
extern aegis_memcmp
extern aegis_memcpy
extern aegis_memset

section .text
global mux_fnv1a_hash
global mux_room_create
global mux_room_get_or_create
global mux_room_lookup
global mux_room_delete
global mux_room_subscribe
global mux_room_unsubscribe
global mux_room_unsubscribe_all
global mux_room_unicast
global mux_room_broadcast
global mux_bridge_pair
global mux_bridge_unpair
global mux_bridge_relay

; room_ptr dst64, idx64 — dst = ctx.rooms + idx * MUX_ROOM_SIZE (ctx in r12)
%macro ROOM_PTR 2
    imul %1, %2, MUX_ROOM_SIZE
    add %1, [r12 + mux_ctx.rooms]
%endmacro

; ----------------------------------------------------------------------------
; mux_fnv1a_hash(rdi=ptr, rsi=len) -> rax = 64-bit FNV-1a hash
; Purpose : Hash a room name with FNV-1a (offset 0xCBF29CE484222325,
;           prime 0x100000001B3).
; Inputs  : rdi = bytes, rsi = length (may be 0 -> returns the offset basis)
; Return  : rax = hash
; Clobbers: rax, rcx, rdx, rsi, rdi
; Stack   : 0 bytes
; ----------------------------------------------------------------------------
mux_fnv1a_hash:
    mov rax, MUX_FNV1A_OFFSET
    mov rdx, MUX_FNV1A_PRIME
.loop:
    test rsi, rsi
    jz .done
    movzx ecx, byte [rdi]
    xor rax, rcx
    imul rax, rdx
    inc rdi
    dec rsi
    jmp .loop
.done:
    ret

; ----------------------------------------------------------------------------
; mux_room_lookup(rdi=ctx*, rsi=name, rdx=name_len) -> rax = mux_room* or 0
; Purpose : Find an active room by name through the FNV-1a bucket chain.
; Inputs  : rdi = mux_ctx*, rsi = name bytes, rdx = length (1..64)
; Return  : rax = room* or 0 if not found / invalid arguments
; Clobbers: rax, rcx, rdx, rsi, rdi, r8
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_room_lookup:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .nf
    cmp dword [rdi + mux_ctx.magic], MUX_CTX_MAGIC
    jne .nf
    test rsi, rsi
    jz .nf
    test rdx, rdx
    jz .nf
    cmp rdx, MUX_MAX_ROOM_NAME
    ja .nf

    mov r12, rdi                ; ctx
    mov r13, rsi                ; name
    mov r14, rdx                ; len
    mov rdi, rsi
    mov rsi, rdx
    call mux_fnv1a_hash
    mov r15, rax                ; hash

    mov ecx, r15d
    and ecx, MUX_ROOM_HASH_MASK
    mov rax, [r12 + mux_ctx.room_buckets]
    mov ebx, [rax + rcx * 4]    ; ebx = chain head idx
.chain:
    cmp ebx, MUX_INVALID_IDX
    je .nf
    cmp ebx, [r12 + mux_ctx.max_rooms]
    jae .nf
    ROOM_PTR rax, rbx
    test dword [rax + mux_room.flags], MUX_ROOM_F_ACTIVE
    jz .next
    cmp [rax + mux_room.name_hash], r15
    jne .next
    cmp [rax + mux_room.name_len], r14d
    jne .next
    lea rdi, [rax + mux_room.name]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcmp
    test rax, rax
    jnz .next
    ROOM_PTR rax, rbx
    FN_EPILOGUE 0
.next:
    ROOM_PTR rax, rbx
    mov ebx, [rax + mux_room.next_chain]
    jmp .chain
.nf:
    xor eax, eax
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_room_create(rdi=ctx*, rsi=name, rdx=len, ecx=acl_required)
;                -> rax = mux_room* (>0) or negative AEGIS_ERR_*
; Purpose : Allocate a room from the O(1) free list, initialise name, hash,
;           ACL requirement and a per-room token bucket (4x conn defaults),
;           and link it at the head of its FNV-1a bucket chain.
; Inputs  : rdi = mux_ctx*, rsi = name, rdx = length (1..64),
;           ecx = MUX_ACL_* bits a subscriber must hold (0 = open)
; Return  : room*, AEGIS_ERR_INVAL, AEGIS_ERR_BAD_STATE (exists),
;           AEGIS_ERR_NOMEM (pool exhausted)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_room_create:
    FN_PROLOGUE 16
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    cmp rdx, MUX_MAX_ROOM_NAME
    ja .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15d, ecx               ; acl_required

    ; Reject duplicates
    call mux_room_lookup
    test rax, rax
    jnz .exists

    mov ebx, [r12 + mux_ctx.room_free_head]
    cmp ebx, MUX_INVALID_IDX
    je .nomem
    cmp ebx, [r12 + mux_ctx.max_rooms]
    jae .nomem
    ROOM_PTR rax, rbx
    mov [rbp + 0], rax          ; room*
    mov ecx, [rax + mux_room.next_free]
    mov [r12 + mux_ctx.room_free_head], ecx

    ; Zero the room, then restore the static slot fields
    mov rdi, rax
    xor esi, esi
    mov edx, MUX_ROOM_SIZE
    call aegis_memset
    mov rax, [rbp + 0]
    mov [rax + mux_room.room_id], ebx
    mov dword [rax + mux_room.sub_cap], MUX_MAX_SUBS_PER_ROOM
    mov dword [rax + mux_room.next_chain], MUX_INVALID_IDX
    mov dword [rax + mux_room.next_free], MUX_INVALID_IDX
    mov dword [rax + mux_room.flags], MUX_ROOM_F_ACTIVE
    mov [rax + mux_room.name_len], r14d
    mov [rax + mux_room.acl_required], r15d

    ; Copy name and hash it
    lea rdi, [rax + mux_room.name]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    mov rdi, r13
    mov rsi, r14
    call mux_fnv1a_hash
    mov rcx, [rbp + 0]
    mov [rcx + mux_room.name_hash], rax

    ; created_ns, then room bucket = 4x default burst/rate
    mov [rbp + 8], rax          ; keep hash
    mov rdi, r12
    call mux_now_ns
    mov rcx, [rbp + 0]
    mov [rcx + mux_room.created_ns], rax
    mov r9, rax                 ; now
    lea rdi, [rcx + mux_room.bucket]
    mov rsi, [r12 + mux_ctx.default_frame_cap]
    shl rsi, 2
    mov rdx, [r12 + mux_ctx.default_frame_rate]
    shl rdx, 2
    mov rcx, [r12 + mux_ctx.default_byte_cap]
    shl rcx, 2
    mov r8, [r12 + mux_ctx.default_byte_rate]
    shl r8, 2
    call mux_bucket_init

    ; Link at the head of its chain
    mov rcx, [rbp + 0]
    mov rax, [rbp + 8]
    and eax, MUX_ROOM_HASH_MASK
    mov rdx, [r12 + mux_ctx.room_buckets]
    mov esi, [rdx + rax * 4]
    mov [rcx + mux_room.next_chain], esi
    mov [rdx + rax * 4], ebx
    inc qword [r12 + mux_ctx.stats + mux_stats.active_rooms]

    mov rax, rcx
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.exists:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_room_get_or_create(rdi=ctx*, rsi=name, rdx=len, ecx=acl_required)
;                       -> rax = mux_room* or negative AEGIS_ERR_*
; Purpose : Return the existing room or create it (acl_required applies only
;           to a newly created room).
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 32 bytes (FN_PROLOGUE 32)
; ----------------------------------------------------------------------------
mux_room_get_or_create:
    FN_PROLOGUE 32
    mov [rbp + 0], rdi
    mov [rbp + 8], rsi
    mov [rbp + 16], rdx
    mov [rbp + 24], rcx
    call mux_room_lookup
    test rax, rax
    jnz .done
    mov rdi, [rbp + 0]
    mov rsi, [rbp + 8]
    mov rdx, [rbp + 16]
    mov rcx, [rbp + 24]
    call mux_room_create
.done:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _room_detach(rdi=conn*, rsi=room*) — internal leaf
; Purpose : Remove conn from room.subs (swap-with-last) and clear the matching
;           conn.room_indices[] slot, room_count and room_bitmask bit.
; Return  : rax = 1 if the connection was a member, else 0
; Clobbers: rax, rcx, rdx, r8, r9, r10
; ----------------------------------------------------------------------------
_room_detach:
    mov rax, [rdi + mux_conn.conn_id]
    mov ecx, [rsi + mux_room.sub_count]
    xor edx, edx
.find:
    cmp edx, ecx
    jae .not_member
    cmp [rsi + mux_room.subs + rdx * 8], rax
    je .found
    inc edx
    jmp .find
.found:
    dec ecx
    mov r8, [rsi + mux_room.subs + rcx * 8]
    mov [rsi + mux_room.subs + rdx * 8], r8
    mov qword [rsi + mux_room.subs + rcx * 8], 0
    mov [rsi + mux_room.sub_count], ecx

    mov r9d, [rsi + mux_room.room_id]
    xor edx, edx
.idx:
    cmp edx, MUX_MAX_ROOMS_PER_CONN
    jae .no_idx
    cmp [rdi + mux_conn.room_indices + rdx * 4], r9d
    je .clear
    inc edx
    jmp .idx
.clear:
    mov dword [rdi + mux_conn.room_indices + rdx * 4], MUX_INVALID_IDX
    cmp dword [rdi + mux_conn.room_count], 0
    je .no_idx
    dec dword [rdi + mux_conn.room_count]
.no_idx:
    cmp r9d, 64
    jae .member
    mov r10d, 1
    mov ecx, r9d
    shl r10, cl
    not r10
    and [rdi + mux_conn.room_bitmask], r10
.member:
    mov eax, 1
    ret
.not_member:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; mux_room_delete(rdi=ctx*, rsi=name, rdx=len) -> rax = status
; Purpose : Unlink an empty room from its bucket chain and return the slot to
;           the free list.
; Return  : AEGIS_OK, AEGIS_ERR_NOT_FOUND, AEGIS_ERR_BAD_STATE (has members)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_room_delete:
    FN_PROLOGUE 0
    mov r12, rdi
    call mux_room_lookup
    test rax, rax
    jz .nf
    mov r13, rax                ; room*
    cmp dword [r13 + mux_room.sub_count], 0
    jne .busy

    ; Walk bucket chain to unlink
    mov rax, [r13 + mux_room.name_hash]
    and eax, MUX_ROOM_HASH_MASK
    mov rdx, [r12 + mux_ctx.room_buckets]
    lea r8, [rdx + rax * 4]     ; r8 = &link (bucket head slot)
    mov r9d, [r13 + mux_room.room_id]
.walk:
    mov ecx, [r8]
    cmp ecx, MUX_INVALID_IDX
    je .unlinked
    cmp ecx, r9d
    je .splice
    ROOM_PTR rax, rcx
    lea r8, [rax + mux_room.next_chain]
    jmp .walk
.splice:
    mov eax, [r13 + mux_room.next_chain]
    mov [r8], eax
.unlinked:
    mov ebx, [r13 + mux_room.room_id]
    mov rdi, r13
    xor esi, esi
    mov edx, MUX_ROOM_SIZE
    call aegis_memset
    mov [r13 + mux_room.room_id], ebx
    mov dword [r13 + mux_room.sub_cap], MUX_MAX_SUBS_PER_ROOM
    mov dword [r13 + mux_room.next_chain], MUX_INVALID_IDX
    mov eax, [r12 + mux_ctx.room_free_head]
    mov [r13 + mux_room.next_free], eax
    mov [r12 + mux_ctx.room_free_head], ebx
    cmp qword [r12 + mux_ctx.stats + mux_stats.active_rooms], 0
    je .ok
    dec qword [r12 + mux_ctx.stats + mux_stats.active_rooms]
.ok:
    xor eax, eax
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
.busy:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_room_subscribe(rdi=ctx*, rsi=conn_id, rdx=name, rcx=name_len)
;                   -> rax = AEGIS_OK or negative AEGIS_ERR_*
; Purpose : Subscribe an ACTIVE connection to a room (created on demand).
;           Requires ACL SUBSCRIBE and every bit of room.acl_required.
;           Idempotent when already a member.
; Return  : AEGIS_OK, NOT_FOUND (conn), BAD_STATE (not ACTIVE), AUTH (ACL),
;           OVERFLOW (conn already in 16 rooms), NOMEM (room/pool full)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_room_subscribe:
    FN_PROLOGUE 16
    mov r12, rdi
    mov [rbp + 0], rdx          ; name
    mov [rbp + 8], rcx          ; len
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r13, rax                ; conn*
    cmp dword [r13 + mux_conn.state], MUX_STATE_ACTIVE
    jne .bad_state
    test dword [r13 + mux_conn.acl_mask], MUX_ACL_SUBSCRIBE
    jz .auth

    mov rdi, r12
    mov rsi, [rbp + 0]
    mov rdx, [rbp + 8]
    xor ecx, ecx
    call mux_room_get_or_create
    test rax, rax
    js .ret
    mov r14, rax                ; room*

    mov eax, [r14 + mux_room.acl_required]
    mov ecx, [r13 + mux_conn.acl_mask]
    not ecx
    test eax, ecx
    jnz .auth

    ; Already a member?
    mov r9d, [r14 + mux_room.room_id]
    xor ecx, ecx
    xor edx, edx
    mov r10d, -1                ; first free index slot
.scan:
    cmp ecx, MUX_MAX_ROOMS_PER_CONN
    jae .scanned
    mov eax, [r13 + mux_conn.room_indices + rcx * 4]
    cmp eax, r9d
    je .ok
    cmp eax, MUX_INVALID_IDX
    jne .scan_next
    test r10d, r10d
    jns .scan_next
    mov r10d, ecx
.scan_next:
    inc ecx
    jmp .scan
.scanned:
    test r10d, r10d
    js .overflow
    mov ecx, [r14 + mux_room.sub_count]
    cmp ecx, [r14 + mux_room.sub_cap]
    jae .nomem

    mov [r13 + mux_conn.room_indices + r10 * 4], r9d
    inc dword [r13 + mux_conn.room_count]
    mov rax, [r13 + mux_conn.conn_id]
    mov [r14 + mux_room.subs + rcx * 8], rax
    inc ecx
    mov [r14 + mux_room.sub_count], ecx
    cmp r9d, 64
    jae .ok
    mov r10d, 1
    mov ecx, r9d
    shl r10, cl
    or [r13 + mux_conn.room_bitmask], r10
.ok:
    xor eax, eax
.ret:
    FN_EPILOGUE 16
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16
.auth:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 16
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 16
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_room_unsubscribe(rdi=ctx*, rsi=conn_id, rdx=name, rcx=name_len)
;                     -> rax = AEGIS_OK or negative AEGIS_ERR_*
; Purpose : Remove one membership. Rooms are kept (empty) until deleted.
; Return  : AEGIS_OK, NOT_FOUND (conn, room, or not a member)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_room_unsubscribe:
    FN_PROLOGUE 16
    mov r12, rdi
    mov [rbp + 0], rdx
    mov [rbp + 8], rcx
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r13, rax
    mov rdi, r12
    mov rsi, [rbp + 0]
    mov rdx, [rbp + 8]
    call mux_room_lookup
    test rax, rax
    jz .nf
    mov rdi, r13
    mov rsi, rax
    call _room_detach
    test rax, rax
    jz .nf
    xor eax, eax
    FN_EPILOGUE 16
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; mux_room_unsubscribe_all(rdi=ctx*, rsi=conn_id) -> rax = AEGIS_OK or <0
; Purpose : Drop every membership of a connection (used on close/evict/free).
; Return  : AEGIS_OK or AEGIS_ERR_NOT_FOUND
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_room_unsubscribe_all:
    FN_PROLOGUE 0
    mov r12, rdi
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r13, rax                ; conn*
    xor ebx, ebx
.loop:
    cmp ebx, MUX_MAX_ROOMS_PER_CONN
    jae .done
    mov ecx, [r13 + mux_conn.room_indices + rbx * 4]
    inc ebx
    cmp ecx, MUX_INVALID_IDX
    je .loop
    cmp ecx, [r12 + mux_ctx.max_rooms]
    jae .loop
    ROOM_PTR rsi, rcx
    mov rdi, r13
    call _room_detach
    jmp .loop
.done:
    mov dword [r13 + mux_conn.room_count], 0
    mov qword [r13 + mux_conn.room_bitmask], 0
    xor eax, eax
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_room_unicast(rdi=ctx*, rsi=conn_id, rdx=opcode, rcx=payload_ptr,
;                  r8=payload_len) -> rax = encoded bytes or negative
; Purpose : Encode and enqueue one WebSocket frame to a single connection.
; Return  : bytes queued, or NOT_FOUND / BACKPRESSURE / CLOSED / INVAL
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_room_unicast:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rdx
    mov r14, rcx
    mov r15, r8
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov rdi, r12
    mov rsi, rax
    mov rdx, r13
    mov rcx, r14
    mov r8, r15
    call mux_bp_enqueue_frame
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_room_broadcast(rdi=ctx*, rsi=room*, rdx=sender_conn_id, rcx=opcode,
;                    r8=payload_ptr, r9=payload_len) -> rax = delivered count
; Purpose : Deliver one frame to every subscriber of the room. A non-zero
;           sender_conn_id is excluded (exclude_sender). Subscribers whose
;           TX ring is at/over high_water, or cannot fit the frame, are
;           isolated: only that subscriber becomes CLOSING (Close 1008 or
;           HARD_DROP) and is unsubscribed; delivery continues to the rest.
; Inputs  : rdi = mux_ctx*, rsi = room*, rdx = sender conn_id (0 = none),
;           rcx = WS_OP_*, r8 = payload, r9 = payload length
; Return  : number of subscribers that received the frame, or <0 on
;           invalid arguments / inactive room
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 32 bytes (FN_PROLOGUE 32): [0]=delivered [8]=ptr [16]=len [24]=cid
; ----------------------------------------------------------------------------
mux_room_broadcast:
    FN_PROLOGUE 32
    call mux_validate_ctx
    test rax, rax
    jnz .inval
    test rsi, rsi
    jz .inval
    test dword [rsi + mux_room.flags], MUX_ROOM_F_ACTIVE
    jz .inactive

    mov r12, rdi                ; ctx
    mov r13, rsi                ; room*
    mov r14, rdx                ; sender (0 = none)
    mov r15, rcx                ; opcode
    mov [rbp + 8], r8
    mov [rbp + 16], r9
    mov qword [rbp + 0], 0
    xor ebx, ebx                ; i

.loop:
    cmp ebx, [r13 + mux_room.sub_count]
    jae .done
    mov rsi, [r13 + mux_room.subs + rbx * 8]
    mov [rbp + 24], rsi
    test r14, r14
    jz .deliver
    cmp rsi, r14
    je .advance                 ; exclude_sender
.deliver:
    mov rdi, r12
    call mux_session_lookup
    test rax, rax
    jz .advance                 ; stale handle (ABA-safe skip)
    mov rsi, rax
    mov rdi, r12
    mov rdx, r15
    mov rcx, [rbp + 8]
    mov r8, [rbp + 16]
    call mux_bp_enqueue_frame
    test rax, rax
    jns .delivered
    cmp rax, AEGIS_ERR_BACKPRESSURE
    je .abort_bp
    jmp .check_removed          ; CLOSED / INVAL: skip this subscriber
.delivered:
    inc qword [rbp + 0]
    jmp .check_removed

.abort_bp:
    ; Ring refused the frame: report the backpressure to the caller.
    FN_EPILOGUE 32

.check_removed:
    ; A removed subscriber was swap-replaced by the last entry: revisit slot i.
    cmp ebx, [r13 + mux_room.sub_count]
    jae .done
    mov rax, [rbp + 24]
    cmp [r13 + mux_room.subs + rbx * 8], rax
    jne .loop
.advance:
    inc ebx
    jmp .loop

.done:
    inc qword [r13 + mux_room.msg_count]
    mov rax, [rbp + 16]
    add [r13 + mux_room.byte_count], rax
    mov rax, [rbp + 0]
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
.inactive:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; mux_bridge_pair(rdi=ctx*, rsi=conn_a, rdx=conn_b) -> rax = status
; Purpose : Pair two ACTIVE connections (both holding ACL BRIDGE) as relay
;           peers for the reencrypt path.
; Return  : AEGIS_OK, NOT_FOUND, INVAL (same conn), BAD_STATE (not ACTIVE or
;           already bridged), AUTH (missing BRIDGE permission)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_bridge_pair:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    cmp r13, r14
    je .inval
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r15, rax
    mov rdi, r12
    mov rsi, r14
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov rbx, rax                ; b*

    cmp dword [r15 + mux_conn.state], MUX_STATE_ACTIVE
    jne .bad
    cmp dword [rbx + mux_conn.state], MUX_STATE_ACTIVE
    jne .bad
    test dword [r15 + mux_conn.flags], MUX_CONN_F_BRIDGED
    jnz .bad
    test dword [rbx + mux_conn.flags], MUX_CONN_F_BRIDGED
    jnz .bad
    test dword [r15 + mux_conn.acl_mask], MUX_ACL_BRIDGE
    jz .auth
    test dword [rbx + mux_conn.acl_mask], MUX_ACL_BRIDGE
    jz .auth

    mov [r15 + mux_conn.bridge_conn_id], r14
    mov [rbx + mux_conn.bridge_conn_id], r13
    or dword [r15 + mux_conn.flags], MUX_CONN_F_BRIDGED
    or dword [rbx + mux_conn.flags], MUX_CONN_F_BRIDGED
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0
.bad:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0
.auth:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_bridge_unpair(rdi=ctx*, rsi=conn_id) -> rax = status
; Purpose : Break a relay pairing from either side. Idempotent.
; Return  : AEGIS_OK or AEGIS_ERR_NOT_FOUND (conn missing)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 0 bytes (FN_PROLOGUE 0)
; ----------------------------------------------------------------------------
mux_bridge_unpair:
    FN_PROLOGUE 0
    mov r12, rdi
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov r13, rax
    mov rsi, [r13 + mux_conn.bridge_conn_id]
    test rsi, rsi
    jz .clear
    mov rdi, r12
    call mux_session_lookup
    test rax, rax
    jz .clear
    mov qword [rax + mux_conn.bridge_conn_id], 0
    and dword [rax + mux_conn.flags], ~MUX_CONN_F_BRIDGED
.clear:
    mov qword [r13 + mux_conn.bridge_conn_id], 0
    and dword [r13 + mux_conn.flags], ~MUX_CONN_F_BRIDGED
    xor eax, eax
    FN_EPILOGUE 0
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; mux_bridge_relay(rdi=ctx*, rsi=src_conn_id, rdx=opcode, rcx=payload_ptr,
;                  r8=payload_len) -> rax = bytes queued or negative
; Purpose : Forward a payload from src to its bridged peer. With a
;           dispatch.on_reencrypt hook the hook produces the outbound bytes
;           (re-encrypted record) into ctx.scratch_buf and they are queued
;           raw; otherwise the payload is framed as a plain WebSocket frame.
; Return  : bytes queued, NOT_FOUND (src / peer), BAD_STATE (not bridged),
;           or a backpressure / closed error from the enqueue path
; Clobbers: rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11
; Stack   : 16 bytes (FN_PROLOGUE 16)
; ----------------------------------------------------------------------------
mux_bridge_relay:
    FN_PROLOGUE 16
    mov r12, rdi
    mov r13, rdx                ; opcode
    mov r14, rcx                ; ptr
    mov r15, r8                 ; len
    call mux_session_lookup
    test rax, rax
    jz .nf
    mov rbx, rax                ; src*
    test dword [rbx + mux_conn.flags], MUX_CONN_F_BRIDGED
    jz .bad
    mov rdi, r12
    mov rsi, [rbx + mux_conn.bridge_conn_id]
    call mux_session_lookup
    test rax, rax
    jz .peer_gone
    mov [rbp + 0], rax          ; dst*

    mov rax, [r12 + mux_ctx.dispatch]
    test rax, rax
    jz .plain
    mov r10, [rax + mux_dispatch_vtable.on_reencrypt]
    test r10, r10
    jz .plain

    ; on_reencrypt(ctx, src, dst, pt, len, out, cap)
    mov rdi, r12
    mov rsi, rbx
    mov rdx, [rbp + 0]
    mov rcx, r14
    mov r8, r15
    mov r9, [r12 + mux_ctx.scratch_buf]
    sub rsp, 16
    mov r11, [r12 + mux_ctx.scratch_cap]
    mov [rsp], r11
    call r10
    add rsp, 16
    test rax, rax
    js .ret
    mov rdi, r12
    mov rsi, [rbp + 0]
    mov rdx, [r12 + mux_ctx.scratch_buf]
    mov rcx, rax
    call mux_bp_enqueue_raw
    jmp .ret

.plain:
    mov rdi, r12
    mov rsi, [rbp + 0]
    mov rdx, r13
    mov rcx, r14
    mov r8, r15
    call mux_bp_enqueue_frame
.ret:
    FN_EPILOGUE 16
.nf:
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16
.bad:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 16
.peer_gone:
    ; Peer vanished: drop the stale link on the source side.
    mov qword [rbx + mux_conn.bridge_conn_id], 0
    and dword [rbx + mux_conn.flags], ~MUX_CONN_F_BRIDGED
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16
