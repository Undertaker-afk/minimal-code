# Worker w2 — module `crypto_kex`

Your directories: `target/src/crypto_kex/` and `target/tests/crypto_kex/` (currently stubs). You own them completely; write nothing else.

## Scope
Asymmetric key exchange and signature primitives for the TLS 1.3 handshake (`X25519` + `Ed25519`) in pure x86-64 NASM:

1. **Field Arithmetic mod $p = 2^{255} - 19$ (`fe25519.asm`):**
   - Multi-limb representation (5×51-bit limbs or 4×64-bit radix-$2^{64}$ limbs with explicit `mul`/`adc`/`sbb` carry chains).
   - `fe_add`, `fe_sub`, `fe_neg`, `fe_mul`, `fe_sq`, `fe_mul121666`, `fe_invert` ($a^{p-2} \bmod p$ via addition chain), `fe_pow2523`, `fe_cswap` (constant-time branchless conditional swap using bitmask, no secret-dependent branches), `fe_reduce` (full canonical reduction modulo $2^{255} - 19$ so `p` reduces to `0`), `fe_frombytes` (clearing bit 255 per RFC 7748), `fe_tobytes`, `fe_iszero`.
2. **X25519 Montgomery Ladder (`x25519.asm`):**
   - Scalar clamping (`k[0] &= 248`, `k[31] &= 127`, `k[31] |= 64`).
   - Constant-time 255-step Montgomery ladder (`x25519_scalarmult(out_shared, scalar, u_coord)` and `x25519_keygen(out_pub, priv_scalar)` using basepoint `u = 9`).
   - All-zero shared secret rejection helper (`x25519_is_low_order`, constant-time check for RFC 7748 §6.1 contributory behavior).
3. **Scalar Arithmetic mod $\ell = 2^{252} + 27742317777372353535851937790883648493$ (`sc25519.asm`):**
   - 64-byte wide reduction (`sc_reduce`) and multiply-add (`sc_muladd(s, a, b, c)`) for Ed25519.
4. **Extended Twisted Edwards Curve & Ed25519 (`ed25519.asm`):**
   - Point representation $(X:Y:Z:T)$ on Ed25519, point addition, doubling, scalar multiplication (constant-time signing + public-key verification), point compression/decompression with square-root check and canonical $x$/$y$ encoding check.
   - `ed25519_sign` and `ed25519_verify` using `crypto_hash` (SHA-512 built in `crypto_kex/sha512.asm` or shared helper — self-contained inside `crypto_kex/` so `crypto_kex` builds standalone with only `core/`!).
   - Note: having a local `sha512.asm` inside `crypto_kex/` (separate from `crypto_hash`'s SHA-256/SHA-1) also creates a realistic codebase distractor for hash routines!

## Structure & Target Size
- Document limb layout, carry invariants, and stack frame scratch sizes in `target/src/crypto_kex/crypto_kex.inc` and `target/src/crypto_kex/info.asm` (`crypto_kex_component_info`).
- Include RFC 7748 test vectors (iterated X25519, edge u-coordinates `0`, `1`, `p-1`, low-order points) and RFC 8032 Ed25519 vectors + `cswap`/ABI register preservation tests in `target/tests/crypto_kex/`.
- Aim for **~3,800–4,500 LOC in `src/crypto_kex/`** and **~800–1,200 LOC in `tests/crypto_kex/`**.
