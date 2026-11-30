//! End-to-end `mc vault` flow through the real binary: two vaults, a key set from stdin, shared and imported.
//! Uses the production Argon2id parameters (the crate is optimised in dev builds) and temp dirs only.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const KEY: &str = "sk-test-not-a-real-key-cli-42";

fn mc(vault: &Path, passphrase: &str, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mc"))
        .arg("vault")
        .arg("--vault")
        .arg(vault)
        .args(args)
        .env("MC_VAULT_PASSPHRASE", passphrase)
        .env_remove("MC_VAULT_PATH")
        .current_dir(vault.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!all.contains(KEY), "a key was printed: {all}");
    assert!(!all.contains(passphrase), "the passphrase was printed: {all}");
    output
}

fn ok(output: &Output) -> String {
    assert!(
        output.status.success(),
        "exit {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn init_set_list_share_import() {
    let dir = tempfile::tempdir().unwrap();
    let alice = dir.path().join("alice.mcv");
    let bob = dir.path().join("bob.mcv");

    assert!(ok(&mc(&alice, "alice-pass", &["init"], None)).contains("fingerprint"));
    ok(&mc(&bob, "bob-pass", &["init"], None));
    assert!(!mc(&alice, "alice-pass", &["init"], None).status.success());

    ok(&mc(&alice, "alice-pass", &["set", "openai"], Some(&format!("{KEY}\n"))));
    assert_eq!(ok(&mc(&alice, "alice-pass", &["list"], None)).trim(), "openai");
    let wrong = mc(&alice, "nope", &["list"], None);
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("wrong passphrase"));

    let alice_pub = dir.path().join("alice.pub");
    let bob_pub = dir.path().join("bob.pub");
    ok(&mc(
        &alice,
        "alice-pass",
        &["export-public", alice_pub.to_str().unwrap()],
        None,
    ));
    ok(&mc(
        &bob,
        "bob-pass",
        &["export-public", bob_pub.to_str().unwrap()],
        None,
    ));
    let fingerprint = ok(&mc(
        &bob,
        "bob-pass",
        &["fingerprint", alice_pub.to_str().unwrap()],
        None,
    ));
    assert_eq!(fingerprint.trim().len(), 39);

    let bundle = dir.path().join("openai.mcshare");
    ok(&mc(
        &alice,
        "alice-pass",
        &[
            "export-for",
            "openai",
            bob_pub.to_str().unwrap(),
            bundle.to_str().unwrap(),
        ],
        None,
    ));
    // The import is refused when the wrong trusted sender is named.
    assert!(
        !mc(
            &bob,
            "bob-pass",
            &["import", bundle.to_str().unwrap(), bob_pub.to_str().unwrap()],
            None
        )
        .status
        .success()
    );
    let imported = ok(&mc(
        &bob,
        "bob-pass",
        &[
            "import",
            bundle.to_str().unwrap(),
            alice_pub.to_str().unwrap(),
            "--as",
            "team-openai",
        ],
        None,
    ));
    assert!(imported.contains("team-openai"));
    assert_eq!(ok(&mc(&bob, "bob-pass", &["list"], None)).trim(), "team-openai");

    ok(&mc(&bob, "bob-pass", &["remove", "team-openai"], None));
    assert_eq!(ok(&mc(&bob, "bob-pass", &["list"], None)).trim(), "");
    assert!(!mc(&bob, "bob-pass", &["remove", "team-openai"], None).status.success());
}
