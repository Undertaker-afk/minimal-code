use mc_fs::{AccessPolicy, WorkspaceFs};

const COMMANDS: [(&str, &str); 8] = [
    ("/help", "Show available commands"),
    ("/model", "List or switch models"),
    ("/plan", "Inspect and plan without making changes"),
    ("/build", "Enable workspace changes and approved commands"),
    ("/thinking", "Toggle the reasoning summary"),
    ("/clear", "Clear the terminal view"),
    ("/quit", "Exit the session"),
    ("/exit", "Exit the session"),
];

pub fn command_help() -> String {
    COMMANDS
        .iter()
        .map(|(name, desc)| format!("{name}  {desc}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn suggestions(input: &str, fs: &WorkspaceFs, models: &[String]) -> Vec<String> {
    if let Some(query) = input.strip_prefix("/model ") {
        return models
            .iter()
            .filter(|id| id.starts_with(query.trim()))
            .take(8)
            .cloned()
            .collect();
    }
    if input.starts_with('/') && !input.contains(char::is_whitespace) {
        return COMMANDS
            .iter()
            .filter(|(name, _)| name.starts_with(input))
            .map(|(name, desc)| format!("{name}  {desc}"))
            .collect();
    }
    let Some(query) = input.split_whitespace().last().and_then(|word| word.strip_prefix('@')) else {
        return Vec::new();
    };
    if input.ends_with(char::is_whitespace) {
        return Vec::new();
    }
    let Ok(walk) = fs.list_directory(".", AccessPolicy::WorkspaceOnly, 12) else {
        return Vec::new();
    };
    let query = query.to_lowercase();
    walk.take(8000)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| Some(entry.path().strip_prefix(fs.root()).ok()?.to_str()?.replace('\\', "/")))
        .filter(|path| path.to_lowercase().contains(&query))
        .take(8)
        .collect()
}

/// Resolve explicit mentions to workspace paths. Content is read through the regular read tool.
pub fn prepare_prompt(prompt: &str, fs: &WorkspaceFs) -> Result<String, String> {
    let mut paths = Vec::new();
    let mut rest = prompt;
    while let Some(index) = rest.find('@') {
        let boundary = index == 0 || rest[..index].ends_with(char::is_whitespace);
        rest = &rest[index + 1..];
        if !boundary || rest.is_empty() {
            continue;
        }
        let path = if let Some(quoted) = rest.strip_prefix('"') {
            let (path, tail) = quoted.split_once('"').ok_or("Unclosed quoted file mention")?;
            rest = tail;
            path
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let path = &rest[..end];
            rest = &rest[end..];
            path
        };
        if path.is_empty() {
            continue;
        }
        let resolved = fs
            .resolve_existing_file(path, AccessPolicy::WorkspaceOnly)
            .map_err(|error| format!("File mention {path:?}: {error}"))?;
        if fs.is_protected(&resolved.key).is_some() {
            return Err(format!("File mention {path:?} is protected"));
        }
        let name = resolved.key.to_string();
        if !paths.contains(&name) {
            paths.push(name);
        }
    }
    if paths.is_empty() {
        return Ok(prompt.to_owned());
    }
    let paths = serde_json::to_string(&paths).map_err(|error| error.to_string())?;
    Ok(format!(
        "{prompt}\n\nWorkspace file references (use the read tool as needed): {paths}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_resolve_inside_the_workspace() {
        let fs = WorkspaceFs::new(env!("CARGO_MANIFEST_DIR")).unwrap();
        let prompt = prepare_prompt("Read @\"Cargo.toml\" and @Cargo.toml", &fs).unwrap();
        assert!(prompt.ends_with("[\"Cargo.toml\"]"));
        assert!(prepare_prompt("Read @../mc-cli/Cargo.toml", &fs).is_err());
        assert_eq!(prepare_prompt("Email a@b", &fs).unwrap(), "Email a@b");
    }
}
