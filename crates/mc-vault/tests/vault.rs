//! Vault behaviour: round trips, wrong passphrase, tamper and rollback detection, share bundles, redaction.
//! No network; temp dirs; cheap Argon2id parameters via `VaultOptions::insecure_for_tests`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use mc_settings::{CredentialRef, CredentialStore, SecretString};
use mc_vault::{KdfParams, PublicIdentity, Vault, VaultCredentialBackend, VaultError, VaultOptions};

const KEY: &str = "sk-test-not-a-real-key-0123456789";

fn opts() -> VaultOptions {
    VaultOptions::insecure_for_tests()
}

fn pass(text: &str) -> SecretString {
    SecretString::new(text)
}

fn new_vault(dir: &tempfile::TempDir, file: &str) -> (PathBuf, Vault) {
    let path = dir.path().join(file);
    let vault = Vault::create(&path, &pass("correct horse"), &opts()).unwrap();
    (path, vault)
}

#[test]
fn round_trip_set_save_unlock_get_remove() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut vault) = new_vault(&dir, "v.mcv");
    assert_eq!(vault.revision(), 1);
    vault.set("openai", &KEY.into()).unwrap();
    vault.set("tnt-flo", &"sk-other".into()).unwrap();
    vault.save().unwrap();
    assert_eq!(vault.revision(), 2);

    let raw = fs::read(&path).unwrap();
    assert!(
        !raw.windows(KEY.len()).any(|w| w == KEY.as_bytes()),
        "plaintext key on disk"
    );

    let mut reopened = Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap();
    assert_eq!(reopened.id(), vault.id());
    assert_eq!(reopened.revision(), 2);
    assert_eq!(reopened.names(), vec!["openai", "tnt-flo"]);
    assert_eq!(reopened.get("openai").unwrap().unwrap().expose(), KEY);
    assert_eq!(reopened.get("missing").unwrap(), None);

    assert!(reopened.remove("openai"));
    assert!(!reopened.remove("openai"));
    reopened.save().unwrap();
    let again = Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap();
    assert_eq!(again.names(), vec!["tnt-flo"]);
    assert_eq!(again.revision(), 3);
}

#[test]
fn wrong_passphrase_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = new_vault(&dir, "v.mcv");
    let err = Vault::unlock(&path, &pass("wrong horse"), &opts()).unwrap_err();
    assert!(matches!(err, VaultError::WrongPassphrase), "{err:?}");
}

#[test]
fn create_refuses_overwrite_empty_passphrase_and_weak_kdf() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = new_vault(&dir, "v.mcv");
    assert!(matches!(
        Vault::create(&path, &pass("x"), &opts()).unwrap_err(),
        VaultError::AlreadyExists(_)
    ));
    assert!(matches!(
        Vault::create(dir.path().join("e.mcv"), &pass(""), &opts()).unwrap_err(),
        VaultError::EmptySecret(_)
    ));
    let weak = VaultOptions {
        kdf: KdfParams::INSECURE_TEST,
        ..VaultOptions::default()
    };
    assert!(matches!(
        Vault::create(dir.path().join("w.mcv"), &pass("x"), &weak).unwrap_err(),
        VaultError::WeakKdf { .. }
    ));
    // A vault written with test parameters is refused by the production policy.
    let err = Vault::unlock(&path, &pass("correct horse"), &VaultOptions::default()).unwrap_err();
    assert!(matches!(err, VaultError::WeakKdf { .. }), "{err:?}");
}

#[test]
fn flipping_any_byte_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut vault) = new_vault(&dir, "v.mcv");
    vault.set("openai", &KEY.into()).unwrap();
    vault.save().unwrap();
    let original = fs::read(&path).unwrap();
    for i in 0..original.len() {
        let mut bytes = original.clone();
        bytes[i] ^= 0x01;
        fs::write(&path, &bytes).unwrap();
        match Vault::unlock(&path, &pass("correct horse"), &opts()) {
            Err(_) => {}
            Ok(v) => panic!("byte {i} flipped but the vault unlocked: {v:?}"),
        }
    }
    fs::write(&path, &original).unwrap();
    Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap();
}

#[test]
fn typed_errors_for_unsigned_unknown_version_and_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = new_vault(&dir, "v.mcv");
    let original = fs::read(&path).unwrap();
    let unlock = || Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap_err();

    // Strip the signature field: magic(8) + version(2) + body length(4) + body.
    let body_len = u32::from_le_bytes(original[10..14].try_into().unwrap()) as usize;
    fs::write(&path, &original[..14 + body_len]).unwrap();
    assert!(matches!(unlock(), VaultError::Unsigned), "{:?}", unlock());

    let mut empty_sig = original[..14 + body_len].to_vec();
    empty_sig.extend_from_slice(&0u32.to_le_bytes());
    fs::write(&path, &empty_sig).unwrap();
    assert!(matches!(unlock(), VaultError::Unsigned));

    let mut v2 = original.clone();
    v2[8] = 2;
    fs::write(&path, &v2).unwrap();
    assert!(matches!(
        unlock(),
        VaultError::UnsupportedVersion { found: 2, supported: 1 }
    ));

    fs::write(&path, b"hello").unwrap();
    assert!(matches!(unlock(), VaultError::NotAVault(_)));

    let missing = Vault::unlock(dir.path().join("nope.mcv"), &pass("x"), &opts()).unwrap_err();
    assert!(matches!(missing, VaultError::NotFound(_)));
}

#[test]
fn swapping_in_another_vault_is_rejected() {
    // An attacker replaces the file with their own, validly signed vault: the user's passphrase fails.
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = new_vault(&dir, "mine.mcv");
    let other = dir.path().join("theirs.mcv");
    Vault::create(&other, &pass("attacker"), &opts()).unwrap();
    fs::copy(&other, &path).unwrap();
    assert!(matches!(
        Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap_err(),
        VaultError::WrongPassphrase
    ));
}

#[test]
fn rollback_and_concurrent_writers_are_detected() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut vault) = new_vault(&dir, "v.mcv");
    vault.set("a", &"sk-a".into()).unwrap();
    vault.save().unwrap(); // revision 2
    let old = fs::read(&path).unwrap();
    vault.set("b", &"sk-b".into()).unwrap();
    vault.save().unwrap(); // revision 3
    let seen = vault.revision();
    assert_eq!(mc_vault::verified_revision(&path).unwrap(), 3);

    // Restore the old, validly signed file: unlock with the remembered revision refuses it.
    fs::write(&path, &old).unwrap();
    let options = VaultOptions {
        min_revision: Some(seen),
        ..opts()
    };
    assert!(matches!(
        Vault::unlock(&path, &pass("correct horse"), &options).unwrap_err(),
        VaultError::Rollback {
            found: 2,
            expected_at_least: 3
        }
    ));
    // The live handle refuses to save over a file it did not write last.
    vault.set("c", &"sk-c".into()).unwrap();
    assert!(matches!(
        vault.save().unwrap_err(),
        VaultError::RevisionConflict {
            expected: 3,
            on_disk: 2
        }
    ));
}

#[test]
fn change_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut vault) = new_vault(&dir, "v.mcv");
    vault.set("openai", &KEY.into()).unwrap();
    vault.change_passphrase(&pass("new phrase"), &opts()).unwrap();
    vault.save().unwrap();
    assert!(matches!(
        Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap_err(),
        VaultError::WrongPassphrase
    ));
    let v = Vault::unlock(&path, &pass("new phrase"), &opts()).unwrap();
    assert_eq!(v.get("openai").unwrap().unwrap().expose(), KEY);
}

#[test]
fn invalid_names_and_empty_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut vault) = new_vault(&dir, "v.mcv");
    for bad in ["", " lead", "trail ", "new\nline", &"x".repeat(129)] {
        assert!(matches!(
            vault.set(bad, &"k".into()).unwrap_err(),
            VaultError::InvalidName(_)
        ));
    }
    assert!(matches!(
        vault.set("ok", &"  ".into()).unwrap_err(),
        VaultError::EmptySecret(_)
    ));
}

#[test]
fn share_bundle_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut alice) = new_vault(&dir, "alice.mcv");
    let bob_path = dir.path().join("bob.mcv");
    let mut bob = Vault::create(&bob_path, &pass("bob pass"), &opts()).unwrap();
    alice.set("openai", &KEY.into()).unwrap();

    // Identities are exchanged as self-signed files; fingerprints are compared out of band.
    let alice_pub = PublicIdentity::from_bytes(&alice.export_public().unwrap()).unwrap();
    let bob_pub = PublicIdentity::from_bytes(&bob.export_public().unwrap()).unwrap();
    assert_eq!(bob_pub, bob.public_identity());
    assert_eq!(bob_pub.fingerprint().len(), 8 * 4 + 7);
    assert_ne!(alice_pub.fingerprint(), bob_pub.fingerprint());

    let bundle = alice.export_for("openai", &bob_pub).unwrap();
    assert!(!bundle.windows(KEY.len()).any(|w| w == KEY.as_bytes()));
    let stored = bob.import_shared(&bundle, &alice_pub, None).unwrap();
    assert_eq!(stored, "openai");
    bob.save().unwrap();
    let bob = Vault::unlock(&bob_path, &pass("bob pass"), &opts()).unwrap();
    assert_eq!(bob.get("openai").unwrap().unwrap().expose(), KEY);

    // Rename on import.
    let mut carol = Vault::create(dir.path().join("carol.mcv"), &pass("c"), &opts()).unwrap();
    let to_carol = alice.export_for("openai", &carol.public_identity()).unwrap();
    assert_eq!(
        carol.import_shared(&to_carol, &alice_pub, Some("from-alice")).unwrap(),
        "from-alice"
    );
    // A bundle for Carol cannot be imported by Bob.
    let mut bob = bob;
    assert!(matches!(
        bob.import_shared(&to_carol, &alice_pub, None).unwrap_err(),
        VaultError::WrongRecipient
    ));
    // Exporting a missing entry.
    assert!(matches!(
        alice.export_for("nope", &bob_pub).unwrap_err(),
        VaultError::NoEntry(_)
    ));
}

#[test]
fn forged_or_tampered_bundles_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut alice) = new_vault(&dir, "alice.mcv");
    let (_, mut mallory) = new_vault(&dir, "mallory.mcv");
    let (_, mut bob) = new_vault(&dir, "bob.mcv");
    alice.set("openai", &KEY.into()).unwrap();
    mallory.set("openai", &"sk-mallory".into()).unwrap();
    let alice_pub = alice.public_identity();
    let bob_pub = bob.public_identity();

    // Mallory signs a bundle with her own key; Bob trusts only Alice.
    let forged = mallory.export_for("openai", &bob_pub).unwrap();
    assert!(matches!(
        bob.import_shared(&forged, &alice_pub, None).unwrap_err(),
        VaultError::UntrustedSender
    ));

    // Any flipped byte of a genuine bundle is rejected.
    let genuine = alice.export_for("openai", &bob_pub).unwrap();
    for i in (0..genuine.len()).step_by(7) {
        let mut bytes = genuine.clone();
        bytes[i] ^= 0x80;
        assert!(bob.import_shared(&bytes, &alice_pub, None).is_err(), "byte {i}");
    }
    assert!(!bob.contains("openai"));
    bob.import_shared(&genuine, &alice_pub, None).unwrap();

    // A tampered public identity file fails its self-signature.
    let mut identity = alice.export_public().unwrap();
    identity[40] ^= 1;
    assert!(PublicIdentity::from_bytes(&identity).is_err());
}

#[test]
fn secrets_never_appear_in_debug_or_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut vault) = new_vault(&dir, "v.mcv");
    vault.set("openai", &KEY.into()).unwrap();
    vault.save().unwrap();
    let secret = vault.get("openai").unwrap().unwrap();
    for text in [
        format!("{vault:?}"),
        format!("{:?}", vault.public_identity()),
        format!("{secret:?}"),
        format!("{secret}"),
    ] {
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains("correct horse"), "{text}");
    }
    let err = Vault::unlock(&path, &pass("correct horse!"), &opts()).unwrap_err();
    assert!(!format!("{err} {err:?}").contains("correct horse"));
    let err = vault.set("bad\n", &KEY.into()).unwrap_err();
    assert!(!format!("{err} {err:?}").contains(KEY));
}

#[test]
fn credential_store_over_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    let (path, vault) = new_vault(&dir, "v.mcv");
    let backend = VaultCredentialBackend::new(vault);
    let store = CredentialStore::new(Arc::new(backend)).with_env_lookup(|_| None);
    let reference = CredentialRef::store("minimal-code", "openai");
    assert_eq!(store.resolve(&reference).unwrap(), None);
    store.save(&reference, &KEY.into()).unwrap();
    assert_eq!(store.resolve(&reference).unwrap().unwrap().expose(), KEY);
    // Persisted by `save`.
    let reopened = Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap();
    assert_eq!(reopened.get("openai").unwrap().unwrap().expose(), KEY);
    assert!(store.delete(&reference).unwrap());
    assert!(!store.delete(&reference).unwrap());
}

#[test]
fn failed_backend_write_preserves_the_previous_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (path, vault) = new_vault(&dir, "v.mcv");
    let backend = VaultCredentialBackend::new(vault);
    let store = CredentialStore::new(Arc::new(backend)).with_env_lookup(|_| None);
    let reference = CredentialRef::store("minimal-code", "openai");
    store.save(&reference, &KEY.into()).unwrap();

    let mut newer = Vault::unlock(&path, &pass("correct horse"), &opts()).unwrap();
    newer.save().unwrap();

    assert!(store.save(&reference, &"synthetic-replacement".into()).is_err());
    assert!(store.delete(&reference).is_err());
    assert_eq!(store.resolve(&reference).unwrap().unwrap().expose(), KEY);
}
