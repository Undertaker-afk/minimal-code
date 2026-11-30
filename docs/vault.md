# Credential vault

`mc-vault` is an encrypted, signed file that holds provider API keys. Use it in place of the OS keychain, or as a
fallback when no keychain exists (headless Linux, CI, portable installs). It can also hand a single key to another
person without the key ever being readable in transit.

## Threat model

**Protects**

- Keys at rest. The passphrase protects the API key values in a copied vault. Provider names, the revision, and public identity are visible. Argon2id makes guessing the passphrase expensive.
- Keys in transit to a friend. A share bundle can only be opened by the recipient vault's private keys. It is
  signed by the sender, so a forged or modified bundle is rejected.
- Tampering with the file. Every save signs the whole file, and unlock checks that signature before anything
  else. A replacement encrypted under a different passphrase fails to unlock. The embedded signing key alone cannot authenticate the vault's identity. With `VaultOptions::min_revision`, a restored older copy is reported as a rollback.
- Harvest-now-decrypt-later. Encryption is hybrid: ML-KEM-768 plus X25519. Signatures use Falcon-512.

**Does not protect**

- Malware or another user on an unlocked machine. Once the vault is unlocked, the keys are in process memory,
  and the passphrase may be in `MC_VAULT_PASSPHRASE`. Anyone who can read either has the keys.
- Weak passphrases. Argon2id slows guessing down; it cannot make a guessable passphrase safe.
- Identity verification. A public identity file proves it is intact, not whose it is. Compare fingerprints
  (`mc vault fingerprint friend.pub`) over a second channel before trusting it.
- Rollback across sessions. Detection needs the caller to remember the last revision it saw. The CLI does not
  remember it yet.

## Usage

```text
mc vault init                                  # create; prints the fingerprint
mc vault set openai                            # key from a no-echo prompt, or one line of stdin
mc vault list
mc vault remove <provider>
mc vault export-public [me.pub]                # send this to people who share keys with you
mc vault export-for openai friend.pub          # writes openai.mcshare, sealed to the friend's vault
mc vault import openai.mcshare sender.pub [--as NAME]
mc vault fingerprint someone.pub
```

- The passphrase comes from `MC_VAULT_PASSPHRASE` or a no-echo prompt.
- Key values never come from argv.
- The location is `--vault FILE`, then `MC_VAULT_PATH`, then `<data dir>/vault.mcv`.

**Provider lookup** ([provider.rs](../crates/mc-runtime/src/provider.rs) and
[vault.rs](../crates/mc-runtime/src/vault.rs)). The vault is checked after an explicit `[providers]`/settings key
and before environment variables. It is used only when a host has installed an unlocked vault (`install_vault`), or
when `MC_VAULT_PASSPHRASE` is set and the vault file exists. In that second case the vault is unlocked once per
process. Entries are named by provider id. `VaultCredentialBackend` plugs the vault into
`mc_settings::CredentialStore` as a regular credential backend.

## Cryptography

| Purpose | Choice |
|---|---|
| Passphrase → key-encryption key (KEK) | Argon2id v1.3. Default m=64 MiB, t=3, p=4 (RFC 9106, second recommendation). 16-byte random salt. Parameters are stored in the header. Unlock refuses parameters below m=19 MiB / t=2 and above 4 GiB / t=64 / p=64. |
| Private keys at rest | XChaCha20-Poly1305 under the KEK. AAD = label, version, vault id, KDF parameters, salt and all public keys. |
| Identity | ML-KEM-768 (stored as its 64-byte seed), X25519, and FN-DSA/Falcon-512 |
| Entry / share encryption | ML-KEM-768 encapsulation and an ephemeral X25519 key. HKDF-SHA256 (salt `mc-vault/v1/hybrid-kem`) over both shared secrets, bound to the ML-KEM ciphertext, the ephemeral X25519 key, the recipient's X25519 key and SHA-256 of the recipient's ML-KEM key. Then XChaCha20-Poly1305 with a fresh random nonce. The vault format uses its own hybrid construction. |
| Entry AAD | label, format version, vault id, entry name |
| Share AAD | label, format version, sender vault id, recipient vault id, entry name |
| Signatures | Falcon-512 with domain contexts `mc-vault/v1/file`, `…/public` and `…/share` |

## File format (version 1)

All three file kinds use one container. Integers are little-endian, and a *blob* is a `u32` length followed by
that many bytes.

```text
magic[8] | version u16 | body blob | signature blob     (the signature covers everything before it)
```

| Kind | Magic | Body |
|---|---|---|
| vault (`.mcv`) | `MCVAULT\0` | `vault_id[16] · kdf_id u8 (1 = Argon2id v1.3) · m u32 · t u32 · p u32 · salt[16] · mlkem_ek blob · x25519_pk[32] · falcon_vk blob · keys_nonce[24] · keys_ct blob · revision u64 · count u32 · count × (name blob · sealed)` |
| public identity | `MCVPUB\0\0` | `vault_id[16] · mlkem_ek blob · x25519_pk[32] · falcon_vk blob` (self-signed) |
| share bundle | `MCVSHR\0\0` | `sender_id[16] · recipient_id[16] · name blob · sealed` (signed by the sender) |

`sealed` = `mlkem_ct blob · x25519_eph[32] · nonce[24] · ciphertext blob`.

Unlock and load return typed errors in this order:

1. `NotAVault` (wrong magic).
2. `UnsupportedVersion`.
3. `Malformed` (bad structure).
4. `Unsigned`.
5. `BadSignature`.
6. `Rollback`.
7. `WeakKdf`.
8. `WrongPassphrase`.

`save` writes the file atomically, using the same temp-file, fsync and rename sequence as the settings store. It
holds an exclusive lock on the adjacent `.lock` file while it checks the saved revision and writes the update.
A stale handle gets `RevisionConflict`. Keep the lock file in place while using the vault.

## Out of scope (for now)

- Persisting the last-seen revision for cross-session rollback detection.
- Passphrase change from the CLI (`Vault::change_passphrase` exists).
- A desktop unlock prompt.
- Text armour for bundles.
