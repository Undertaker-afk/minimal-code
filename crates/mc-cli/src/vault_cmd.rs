//! `mc vault ...`: manage the encrypted provider-key vault (docs/vault.md).
//!
//! The passphrase comes from `MC_VAULT_PASSPHRASE` or a no-echo prompt; key values come from a no-echo prompt or
//! one line of stdin, never from argv. Nothing here prints a key.

use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use mc_runtime::vault::{PASSPHRASE_ENV, vault_path};
use mc_settings::SecretString;
use mc_vault::{PublicIdentity, Vault, VaultOptions};
use zeroize::Zeroizing;

pub(crate) const USAGE: &str = "usage: mc vault [--vault FILE] <command>
  init                                   create a new vault
  set <provider>                         store a key (no-echo prompt, or one line on stdin)
  list                                   list stored providers
  remove <provider>                      delete a key
  export-public [FILE]                   write this vault's public identity (default vault.pub)
  export-for <provider> <recipient.pub> [FILE]
                                         seal one key to another vault (default <provider>.mcshare)
  import <bundle> <sender.pub> [--as NAME]
                                         verify and store a key shared with you
  fingerprint <file.pub>                 show a public identity's fingerprint
passphrase: MC_VAULT_PASSPHRASE or prompt; vault location: --vault, MC_VAULT_PATH, or the data directory";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Init,
    Set(String),
    List,
    Remove(String),
    ExportPublic(PathBuf),
    ExportFor {
        provider: String,
        recipient: PathBuf,
        out: PathBuf,
    },
    Import {
        bundle: PathBuf,
        sender: PathBuf,
        store_as: Option<String>,
    },
    Fingerprint(PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct VaultArgs {
    pub(crate) path: Option<PathBuf>,
    pub(crate) command: Command,
}

/// Parse the arguments after `vault`.
pub(crate) fn parse(args: &[String]) -> Result<VaultArgs, String> {
    let mut path = None;
    let mut store_as = None;
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--vault" => path = Some(PathBuf::from(it.next().ok_or("--vault requires a path")?)),
            "--as" => store_as = Some(it.next().ok_or("--as requires a name")?.clone()),
            "-h" | "--help" => return Err(USAGE.into()),
            x if x.starts_with('-') => return Err(format!("unknown option: {x}\n{USAGE}")),
            x => positional.push(x.to_owned()),
        }
    }
    let (name, rest) = positional.split_first().ok_or(USAGE)?;
    let arity = |min: usize, max: usize| {
        if (min..=max).contains(&rest.len()) {
            Ok(())
        } else {
            Err(format!("wrong number of arguments for `{name}`\n{USAGE}"))
        }
    };
    let command = match name.as_str() {
        "init" => arity(0, 0).map(|_| Command::Init)?,
        "set" => arity(1, 1).map(|_| Command::Set(rest[0].clone()))?,
        "list" => arity(0, 0).map(|_| Command::List)?,
        "remove" => arity(1, 1).map(|_| Command::Remove(rest[0].clone()))?,
        "export-public" => {
            arity(0, 1)?;
            Command::ExportPublic(rest.first().map_or_else(|| PathBuf::from("vault.pub"), PathBuf::from))
        }
        "export-for" => {
            arity(2, 3)?;
            Command::ExportFor {
                provider: rest[0].clone(),
                recipient: PathBuf::from(&rest[1]),
                out: rest
                    .get(2)
                    .map_or_else(|| PathBuf::from(format!("{}.mcshare", rest[0])), PathBuf::from),
            }
        }
        "import" => {
            arity(2, 2)?;
            Command::Import {
                bundle: PathBuf::from(&rest[0]),
                sender: PathBuf::from(&rest[1]),
                store_as: store_as.take(),
            }
        }
        "fingerprint" => arity(1, 1).map(|_| Command::Fingerprint(PathBuf::from(&rest[0])))?,
        other => return Err(format!("unknown vault command `{other}`\n{USAGE}")),
    };
    if store_as.is_some() {
        return Err("--as only applies to `import`".into());
    }
    Ok(VaultArgs { path, command })
}

fn passphrase(confirm: bool) -> Result<SecretString, String> {
    if let Some(value) = env::var(PASSPHRASE_ENV).ok().filter(|v| !v.is_empty()) {
        return Ok(SecretString::new(value));
    }
    let first = SecretString::new(rpassword::prompt_password("Vault passphrase: ").map_err(|e| e.to_string())?);
    if confirm {
        let second = SecretString::new(rpassword::prompt_password("Repeat passphrase: ").map_err(|e| e.to_string())?);
        if first != second {
            return Err("passphrases do not match".into());
        }
    }
    Ok(first)
}

fn read_key(provider: &str) -> Result<SecretString, String> {
    if io::stdin().is_terminal() {
        let value = rpassword::prompt_password(format!("API key for {provider}: ")).map_err(|e| e.to_string())?;
        return Ok(SecretString::new(value));
    }
    let mut line = Zeroizing::new(String::new());
    io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(SecretString::new(line.trim_end_matches(['\r', '\n'])))
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn identity(path: &Path) -> Result<PublicIdentity, String> {
    PublicIdentity::from_bytes(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

fn unlock(path: &Path) -> Result<Vault, String> {
    if !path.exists() {
        return Err(format!("no vault at {}; run `mc vault init` first", path.display()));
    }
    Vault::unlock(path, &passphrase(false)?, &VaultOptions::default()).map_err(|e| e.to_string())
}

/// Run a vault command; output goes to `out`, never including a key.
pub(crate) fn run(args: VaultArgs, out: &mut dyn Write) -> Result<(), String> {
    let path = args.path.unwrap_or_else(vault_path);
    let say = |out: &mut dyn Write, text: String| writeln!(out, "{text}").map_err(|e| e.to_string());
    match args.command {
        Command::Init => {
            if path.exists() {
                return Err(format!("a vault already exists at {}", path.display()));
            }
            let vault =
                Vault::create(&path, &passphrase(true)?, &VaultOptions::default()).map_err(|e| e.to_string())?;
            say(out, format!("created vault {}", path.display()))?;
            say(out, format!("fingerprint {}", vault.public_identity().fingerprint()))
        }
        Command::Set(provider) => {
            let mut vault = unlock(&path)?;
            let key = read_key(&provider)?;
            vault.set(&provider, &key).map_err(|e| e.to_string())?;
            vault.save().map_err(|e| e.to_string())?;
            say(out, format!("stored key for {provider}"))
        }
        Command::List => {
            let vault = unlock(&path)?;
            for name in vault.names() {
                say(out, name.to_owned())?;
            }
            Ok(())
        }
        Command::Remove(provider) => {
            let mut vault = unlock(&path)?;
            if !vault.remove(&provider) {
                return Err(format!("no key stored for {provider}"));
            }
            vault.save().map_err(|e| e.to_string())?;
            say(out, format!("removed key for {provider}"))
        }
        Command::ExportPublic(file) => {
            let vault = unlock(&path)?;
            write_new(&file, &vault.export_public().map_err(|e| e.to_string())?)?;
            say(out, format!("wrote {}", file.display()))?;
            say(out, format!("fingerprint {}", vault.public_identity().fingerprint()))
        }
        Command::ExportFor {
            provider,
            recipient,
            out: file,
        } => {
            let recipient = identity(&recipient)?;
            let vault = unlock(&path)?;
            let bundle = vault.export_for(&provider, &recipient).map_err(|e| e.to_string())?;
            write_new(&file, &bundle)?;
            say(out, format!("wrote {} for {}", file.display(), recipient.fingerprint()))?;
            say(
                out,
                "check that fingerprint with the recipient over another channel".into(),
            )
        }
        Command::Import {
            bundle,
            sender,
            store_as,
        } => {
            let sender = identity(&sender)?;
            let bundle = read(&bundle)?;
            let mut vault = unlock(&path)?;
            let name = vault
                .import_shared(&bundle, &sender, store_as.as_deref())
                .map_err(|e| e.to_string())?;
            vault.save().map_err(|e| e.to_string())?;
            say(out, format!("stored key for {name} from {}", sender.fingerprint()))
        }
        Command::Fingerprint(file) => say(out, identity(&file)?.fingerprint()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<VaultArgs, String> {
        parse(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_commands() {
        assert_eq!(p(&["init"]).unwrap().command, Command::Init);
        assert_eq!(p(&["set", "openai"]).unwrap().command, Command::Set("openai".into()));
        let args = p(&["--vault", "x.mcv", "list"]).unwrap();
        assert_eq!(args.path, Some(PathBuf::from("x.mcv")));
        assert_eq!(args.command, Command::List);
        assert_eq!(
            p(&["export-public"]).unwrap().command,
            Command::ExportPublic("vault.pub".into())
        );
        assert_eq!(
            p(&["export-for", "openai", "bob.pub"]).unwrap().command,
            Command::ExportFor {
                provider: "openai".into(),
                recipient: "bob.pub".into(),
                out: "openai.mcshare".into()
            }
        );
        assert_eq!(
            p(&["import", "b.mcshare", "alice.pub", "--as", "team"])
                .unwrap()
                .command,
            Command::Import {
                bundle: "b.mcshare".into(),
                sender: "alice.pub".into(),
                store_as: Some("team".into())
            }
        );
    }

    #[test]
    fn rejects_bad_usage_and_keys_in_argv() {
        assert!(p(&[]).is_err());
        assert!(p(&["set"]).is_err());
        // A key on the command line is an extra positional argument, not accepted.
        assert!(p(&["set", "openai", "sk-live-123"]).is_err());
        assert!(p(&["list", "--as", "x"]).is_err());
        assert!(p(&["frobnicate"]).is_err());
        assert!(p(&["--key", "x", "set", "openai"]).is_err());
    }
}
