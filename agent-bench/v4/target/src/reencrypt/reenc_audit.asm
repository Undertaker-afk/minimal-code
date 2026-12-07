; ============================================================================
; reencrypt/reenc_audit.asm — Auto-Rekey Thresholds, Audit & Key Zeroization
; ============================================================================
; Implements:
;   - Configurable byte/record auto-rekey thresholds (auto_rekey_bytes,
;     auto_rekey_records, and sequence-limit proximity check)
;   - Retired key slot lifecycle with drain reference counting
;   - Deterministic secure zeroization of retired keys & verification
;   - Per-bridge traffic, migration, and zeroization statistics accounting
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern reenc_validate_bridge

section .text
global reenc_audit_configure
global reenc_audit_set_callbacks
global reenc_audit_check_auto_rekey
global reenc_audit_retire_key
global reenc_audit_release_key_ref
global reenc_audit_zeroize_retired
global reenc_audit_get_stats
global reenc_audit_reset_stats
global reenc_audit_verify_zeroized
global _reenc_audit_emit

; ----------------------------------------------------------------------------
; _reenc_audit_emit(rdi=bridge*, rsi=event_code, rdx=val1, rcx=val2) -> void
; Purpose : Internal helper to invoke bridge->audit.audit_cb if configured.
; Inputs  : rdi = bridge*, rsi = REENC_AUDIT_EVT_*, rdx = val1, rcx = val2
; Return  : void
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : leaf / tail-safe
; ----------------------------------------------------------------------------
_reenc_audit_emit:
    test rdi, rdi
    jz .done
    mov rax, [rdi + reenc_bridge.audit + reenc_audit_cfg.audit_cb]
    test rax, rax
    jz .done
    mov r8, [rdi + reenc_bridge.audit + reenc_audit_cfg.audit_ctx]
    ; Shift args: cb(rdi=audit_ctx, rsi=event_code, rdx=val1, rcx=val2)
    mov rdi, r8
    jmp rax
.done:
    ret

; ----------------------------------------------------------------------------
; reenc_audit_configure(rdi=bridge*, rsi=auto_rekey_bytes,
;                       rdx=auto_rekey_records, rcx=strict_zeroize) -> status
; Purpose : Configure auto-rekey byte/record thresholds and zeroization mode.
; Inputs  : rdi = bridge*, rsi = byte threshold (0=off), rdx = record threshold (0=off),
;           ecx = strict_zeroize (0 or 1)
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_configure:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15d, ecx

    call reenc_validate_bridge
    test rax, rax
    jnz .done

    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.auto_rekey_bytes], r13
    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.auto_rekey_records], r14
    and r15d, 1
    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.strict_zeroize], r15d

    ; Enable or clear REENC_FLAG_AUTO_REKEY based on whether either threshold > 0
    mov rax, r13
    or rax, r14
    jz .clear_flag
    or qword [r12 + reenc_bridge.flags], REENC_FLAG_AUTO_REKEY
    jmp .ok
.clear_flag:
    and qword [r12 + reenc_bridge.flags], ~REENC_FLAG_AUTO_REKEY
.ok:
    xor eax, eax
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_set_callbacks(rdi=bridge*, rsi=rekey_cb, rdx=rekey_ctx,
;                           rcx=audit_cb, r8=audit_ctx) -> status
; Purpose : Register optional auto-rekey trigger and audit event callbacks.
; Inputs  : rdi = bridge*, rsi = rekey_cb, rdx = rekey_ctx, rcx = audit_cb, r8 = audit_ctx
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_set_callbacks:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    call reenc_validate_bridge
    test rax, rax
    jnz .done

    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.rekey_cb], r13
    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.rekey_ctx], r14
    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.audit_cb], r15
    mov [r12 + reenc_bridge.audit + reenc_audit_cfg.audit_ctx], rbx
    xor eax, eax
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_check_auto_rekey(rdi=bridge*) -> rax = REENC_REKEY_HIT_* bitmask
; Purpose : Evaluate active tx_key byte/record/seq usage against thresholds.
;           Latches pending_rekey_flags, emits audit event, and invokes
;           rekey_cb(rekey_ctx, bridge*, trigger_flags) if newly triggered.
; Inputs  : rdi = bridge*
; Return  : rax = trigger bitmask (>= 0) or negative error
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_check_auto_rekey:
    FN_PROLOGUE 0
    mov r12, rdi
    call reenc_validate_bridge
    test rax, rax
    jnz .done

    xor r13d, r13d                  ; trigger_flags = 0

    ; Check auto_rekey_bytes
    mov rcx, [r12 + reenc_bridge.audit + reenc_audit_cfg.auto_rekey_bytes]
    test rcx, rcx
    jz .check_records
    mov rdx, [r12 + reenc_bridge.tx_key + aegis_key_material.bytes_used]
    cmp rdx, rcx
    jb .check_records
    or r13d, REENC_REKEY_HIT_BYTES

.check_records:
    mov rcx, [r12 + reenc_bridge.audit + reenc_audit_cfg.auto_rekey_records]
    test rcx, rcx
    jz .check_seq_near
    mov rdx, [r12 + reenc_bridge.tx_key + aegis_key_material.seq]
    cmp rdx, rcx
    jb .check_seq_near
    or r13d, REENC_REKEY_HIT_RECORDS

.check_seq_near:
    mov rcx, [r12 + reenc_bridge.tx_key + aegis_key_material.seq_limit]
    cmp rcx, 16
    jbe .eval_triggers
    sub rcx, 16
    cmp [r12 + reenc_bridge.tx_key + aegis_key_material.seq], rcx
    jb .eval_triggers
    or r13d, REENC_REKEY_HIT_SEQ_NEAR

.eval_triggers:
    test r13, r13
    jz .ret_flags

    ; Check if any new trigger bits were not already latched
    mov r14, [r12 + reenc_bridge.audit + reenc_audit_cfg.pending_rekey_flags]
    mov r15, r13
    not r14
    and r15, r14                    ; newly triggered bits
    or [r12 + reenc_bridge.audit + reenc_audit_cfg.pending_rekey_flags], r13

    test r15, r15
    jz .ret_flags

    ; Emit audit event for auto-rekey trigger
    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_AUTO_REKEY
    mov rdx, r13
    mov rcx, [r12 + reenc_bridge.tx_key + aegis_key_material.epoch]
    and ecx, 0xFFFFFFFF
    call _reenc_audit_emit

    ; Invoke rekey_cb if registered
    mov rax, [r12 + reenc_bridge.audit + reenc_audit_cfg.rekey_cb]
    test rax, rax
    jz .ret_flags
    mov rdi, [r12 + reenc_bridge.audit + reenc_audit_cfg.rekey_ctx]
    mov rsi, r12
    mov rdx, r13
    call rax

.ret_flags:
    mov rax, r13
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_retire_key(rdi=bridge*, rsi=old_key*, rdx=refcnt) -> slot_ptr/err
; Purpose : Move superseded key material into a retired slot for drain tracking.
;           If refcnt == 0 and strict_zeroize is enabled, zeroizes immediately.
; Inputs  : rdi = bridge*, rsi = aegis_key_material*, edx = initial drain_refcnt
; Return  : rax = pointer to reenc_key_slot, or negative error (AEGIS_ERR_NOMEM)
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_retire_key:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14d, edx

    call reenc_validate_bridge
    test rax, rax
    jnz .done
    test r13, r13
    jz .inval

    ; Search for an EMPTY or ZEROIZED retired slot
    xor ecx, ecx
    mov r15, -1
.find_slot:
    cmp ecx, REENC_MAX_RETIRED_SLOTS
    jae .no_slot
    imul rax, rcx, REENC_KEY_SLOT_SIZE
    lea rbx, [r12 + reenc_bridge.retired_slots + rax]
    mov eax, [rbx + reenc_key_slot.slot_state]
    cmp eax, REENC_KEY_EMPTY
    je .found
    cmp eax, REENC_KEY_ZEROIZED
    je .found
    inc ecx
    jmp .find_slot

.no_slot:
    mov rax, AEGIS_ERR_NOMEM
    jmp .done

.found:
    mov r15, rbx
    ; Copy key material into retired slot
    lea rdi, [r15 + reenc_key_slot.mat]
    mov rsi, r13
    mov rdx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy

    mov eax, [r13 + aegis_key_material.epoch]
    mov r8, [r13 + aegis_key_material.seq]
    mov [r15 + reenc_key_slot.retired_seq], r8
    mov [r15 + reenc_key_slot.drain_refcnt], r14d
    inc qword [r12 + reenc_bridge.stats + reenc_stats.keys_retired]

    ; Emit key retired audit event
    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_KEY_RETIRED
    mov edx, eax
    mov rcx, r8
    call _reenc_audit_emit

    ; If refcnt == 0 and strict_zeroize, zeroize slot immediately
    test r14d, r14d
    jnz .keep_retired
    cmp dword [r12 + reenc_bridge.audit + reenc_audit_cfg.strict_zeroize], 0
    je .keep_retired

    mov r8d, [r15 + reenc_key_slot.mat + aegis_key_material.epoch]
    lea rdi, [r15 + reenc_key_slot.mat]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov dword [r15 + reenc_key_slot.slot_state], REENC_KEY_ZEROIZED
    inc qword [r12 + reenc_bridge.stats + reenc_stats.keys_zeroized]

    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_KEY_ZEROIZED
    mov edx, r8d
    xor ecx, ecx
    call _reenc_audit_emit
    jmp .ret_slot

.keep_retired:
    mov dword [r15 + reenc_key_slot.slot_state], REENC_KEY_RETIRED
    inc dword [r12 + reenc_bridge.retired_count]

.ret_slot:
    mov rax, r15
.done:
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_release_key_ref(rdi=bridge*, rsi=epoch_id) -> status
; Purpose : Decrement drain_refcnt on a retired key slot; zeroizes when 0.
; Inputs  : rdi = bridge*, esi = retired epoch_id
; Return  : rax = AEGIS_OK, AEGIS_ERR_NOT_FOUND, or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_release_key_ref:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, esi

    call reenc_validate_bridge
    test rax, rax
    jnz .done

    xor ecx, ecx
.loop:
    cmp ecx, REENC_MAX_RETIRED_SLOTS
    jae .not_found
    imul rax, rcx, REENC_KEY_SLOT_SIZE
    lea rbx, [r12 + reenc_bridge.retired_slots + rax]
    cmp dword [rbx + reenc_key_slot.slot_state], REENC_KEY_RETIRED
    jne .next
    cmp dword [rbx + reenc_key_slot.mat + aegis_key_material.epoch], r13d
    je .found
.next:
    inc ecx
    jmp .loop

.found:
    mov eax, [rbx + reenc_key_slot.drain_refcnt]
    test eax, eax
    jz .maybe_zero
    dec eax
    mov [rbx + reenc_key_slot.drain_refcnt], eax
    test eax, eax
    jnz .ok

.maybe_zero:
    cmp dword [r12 + reenc_bridge.audit + reenc_audit_cfg.strict_zeroize], 0
    je .ok
    lea rdi, [rbx + reenc_key_slot.mat]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov dword [rbx + reenc_key_slot.slot_state], REENC_KEY_ZEROIZED
    cmp dword [r12 + reenc_bridge.retired_count], 0
    je .inc_stat
    dec dword [r12 + reenc_bridge.retired_count]
.inc_stat:
    inc qword [r12 + reenc_bridge.stats + reenc_stats.keys_zeroized]
    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_KEY_ZEROIZED
    mov edx, r13d
    xor ecx, ecx
    call _reenc_audit_emit
.ok:
    xor eax, eax
    FN_EPILOGUE 0
.not_found:
    mov rax, AEGIS_ERR_NOT_FOUND
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_zeroize_retired(rdi=bridge*) -> rax = count_zeroized
; Purpose : Sweep all retired slots with drain_refcnt == 0 and zeroize them.
; Inputs  : rdi = bridge*
; Return  : rax = number of slots zeroized (>= 0) or negative error
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_zeroize_retired:
    FN_PROLOGUE 0
    mov r12, rdi
    call reenc_validate_bridge
    test rax, rax
    jnz .done

    xor r13d, r13d                  ; zeroized count
    xor r14d, r14d                  ; slot index
.loop:
    cmp r14d, REENC_MAX_RETIRED_SLOTS
    jae .ret_cnt
    imul rax, r14, REENC_KEY_SLOT_SIZE
    lea rbx, [r12 + reenc_bridge.retired_slots + rax]
    cmp dword [rbx + reenc_key_slot.slot_state], REENC_KEY_RETIRED
    jne .next
    cmp dword [rbx + reenc_key_slot.drain_refcnt], 0
    jne .next

    mov r15d, [rbx + reenc_key_slot.mat + aegis_key_material.epoch]
    lea rdi, [rbx + reenc_key_slot.mat]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    mov dword [rbx + reenc_key_slot.slot_state], REENC_KEY_ZEROIZED
    cmp dword [r12 + reenc_bridge.retired_count], 0
    je .inc_stats
    dec dword [r12 + reenc_bridge.retired_count]
.inc_stats:
    inc qword [r12 + reenc_bridge.stats + reenc_stats.keys_zeroized]
    inc r13
    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_KEY_ZEROIZED
    mov edx, r15d
    xor ecx, ecx
    call _reenc_audit_emit
.next:
    inc r14d
    jmp .loop

.ret_cnt:
    mov rax, r13
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_get_stats(rdi=bridge*, rsi=out_stats*) -> status
; Purpose : Copy bridge->stats snapshot into caller-provided reenc_stats struct.
; Inputs  : rdi = bridge*, rsi = reenc_stats* (128 bytes)
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_get_stats:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    cmp dword [rdi + reenc_bridge.magic], REENC_MAGIC
    jne .inval

    lea r8, [rdi + reenc_bridge.stats]
    mov rdi, rsi
    mov rsi, r8
    mov rdx, REENC_STATS_SIZE
    call aegis_memcpy
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_reset_stats(rdi=bridge*) -> status
; Purpose : Zero all counters in bridge->stats.
; Inputs  : rdi = bridge*
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_reset_stats:
    FN_PROLOGUE 0
    mov r12, rdi
    call reenc_validate_bridge
    test rax, rax
    jnz .done
    lea rdi, [r12 + reenc_bridge.stats]
    xor esi, esi
    mov rdx, REENC_STATS_SIZE
    call aegis_memset
    xor eax, eax
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_audit_verify_zeroized(rdi=bridge*, rsi=epoch_id) -> 1 / 0 / err
; Purpose : Verify no active retired slot holds epoch_id and all zeroized
;           slots contain only zero bytes in key & iv fields.
; Inputs  : rdi = bridge*, esi = epoch_id
; Return  : rax = 1 if verified zeroized, 0 if still live or non-zero, <0 on err
; Clobbers: rax, rcx, rdx, r8, r9
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_audit_verify_zeroized:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, esi
    call reenc_validate_bridge
    test rax, rax
    jnz .done

    xor ecx, ecx
.loop:
    cmp ecx, REENC_MAX_RETIRED_SLOTS
    jae .verified
    imul rax, rcx, REENC_KEY_SLOT_SIZE
    lea rbx, [r12 + reenc_bridge.retired_slots + rax]
    mov eax, [rbx + reenc_key_slot.slot_state]
    cmp eax, REENC_KEY_RETIRED
    jne .check_zeroed
    cmp dword [rbx + reenc_key_slot.mat + aegis_key_material.epoch], r13d
    je .not_zeroed
    jmp .next

.check_zeroed:
    cmp eax, REENC_KEY_ZEROIZED
    jne .next
    ; Constant-time OR over all 44 bytes of key[32] + iv[12]
    xor r8d, r8d
    xor r9d, r9d
.bscan:
    cmp r9d, 44
    jae .bscan_done
    movzx eax, byte [rbx + reenc_key_slot.mat + aegis_key_material.key + r9]
    or r8d, eax
    inc r9d
    jmp .bscan
.bscan_done:
    test r8d, r8d
    jnz .not_zeroed

.next:
    inc ecx
    jmp .loop

.verified:
    mov eax, 1
    FN_EPILOGUE 0
.not_zeroed:
    xor eax, eax
.done:
    FN_EPILOGUE 0
