//! Live edit and write capture: kinds, exact bytes, rollback and truncation.

use std::{fs, path::Path, sync::Arc};

use mc_agent::{
    AgentEvent, FinishReason, Tool, ToolCtx,
    testing::{Script, ScriptedProvider},
};
use mc_changes::ChangeKind;
use mc_llm::StopReason;
use mc_runtime::{FileSnapshot, HostConfig, Session, SessionEvent, Workspace};
use mc_tokens::ModelRegistry;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

fn call(tool: &dyn Tool, id: &str, args: Value) -> mc_agent::ToolResult {
    Runtime::new()
        .unwrap()
        .block_on(tool.execute(args, ToolCtx::detached(id)))
}

fn tag_from_read(text: &str) -> String {
    let header = text.lines().next().unwrap();
    let hash = header.find('#').unwrap();
    header[hash + 1..].split([' ', ']']).next().unwrap().to_owned()
}

fn disk(root: &Path, rel: &str) -> Vec<u8> {
    fs::read(root.join(rel)).unwrap()
}

#[test]
fn edit_and_write_project_exact_versions_and_skip_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let workspace = Workspace::open(root, Vec::new()).unwrap();
    let write = workspace.tool("write").unwrap();
    let read = workspace.tool("read").unwrap();
    let edit = workspace.tool("edit").unwrap();

    let created = call(&*write, "w1", json!({"path": "note.txt", "content": "one\r\ntwo\n"}));
    assert!(!created.is_error, "{}", created.text);
    let on_disk = disk(root, "note.txt");
    let changes = workspace.uncommitted_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].call_id, "w1");
    assert_eq!(changes[0].tool, "write");
    assert_eq!(changes[0].kind, ChangeKind::Added);
    assert!(changes[0].old_path.is_none());
    assert_eq!(changes[0].new_path.as_deref(), Some("note.txt"));
    assert!(changes[0].before.is_none());
    let after = changes[0].after.as_ref().unwrap();
    assert_eq!(
        after,
        &FileSnapshot::from_bytes(on_disk.clone(), after.tag, after.version)
    );
    assert!(changes[0].patch.starts_with("--- /dev/null\n+++ b/note.txt\n"));

    let unread = call(&*write, "w-deny", json!({"path": "note.txt", "content": "nope\n"}));
    assert!(unread.is_error, "{}", unread.text);
    assert_eq!(workspace.uncommitted_changes().len(), 1);
    assert_eq!(disk(root, "note.txt"), on_disk);

    fs::write(root.join("overwrite.txt"), b"old line\n").unwrap();
    let seen = call(&*read, "r1", json!({"path": "overwrite.txt"}));
    assert!(!seen.is_error, "{}", seen.text);
    assert_eq!(workspace.uncommitted_changes().len(), 1, "reads are not file changes");

    let rewritten = call(&*write, "w2", json!({"path": "overwrite.txt", "content": "new line\n"}));
    assert!(!rewritten.is_error, "{}", rewritten.text);
    let next = disk(root, "overwrite.txt");
    let modified = workspace
        .uncommitted_changes()
        .into_iter()
        .find(|change| change.call_id == "w2")
        .unwrap();
    assert_eq!(modified.kind, ChangeKind::Modified);
    assert_eq!(modified.old_path, modified.new_path);
    assert_eq!(modified.before.unwrap().bytes, b"old line\n");
    assert_eq!(modified.after.unwrap().bytes, next);

    fs::write(root.join("keep.txt"), b"alpha\r\nbeta\n").unwrap();
    fs::write(root.join("gone.txt"), b"delete-me\n").unwrap();
    fs::write(root.join("move.txt"), b"moved\n").unwrap();
    let keep = call(&*read, "r2", json!({"path": "keep.txt"}));
    let gone = call(&*read, "r3", json!({"path": "gone.txt"}));
    let source = call(&*read, "r4", json!({"path": "move.txt"}));
    assert!(!keep.is_error && !gone.is_error && !source.is_error);
    let keep_tag = tag_from_read(&keep.text);
    let gone_tag = tag_from_read(&gone.text);
    let move_tag = tag_from_read(&source.text);
    let original_keep = disk(root, "keep.txt");

    let both = format!("[keep.txt#{keep_tag}]\nPUT 2.=2:\n+BETA\n[gone.txt#{gone_tag}]\nREM\n");
    let edited = call(&*edit, "e1", json!({"input": both}));
    assert!(!edited.is_error, "{}", edited.text);
    let projected = workspace.uncommitted_changes();
    let keep_change = projected
        .iter()
        .find(|change| change.call_id == "e1" && change.new_path.as_deref() == Some("keep.txt"))
        .unwrap();
    assert_eq!(keep_change.kind, ChangeKind::Modified);
    assert_eq!(keep_change.before.as_ref().unwrap().bytes, original_keep);
    assert_eq!(keep_change.after.as_ref().unwrap().bytes, disk(root, "keep.txt"));
    assert!(keep_change.patch.contains("-beta") || keep_change.patch.contains("+BETA"));
    let deleted = projected
        .iter()
        .find(|change| change.call_id == "e1" && change.kind == ChangeKind::Deleted)
        .unwrap();
    assert_eq!(deleted.old_path.as_deref(), Some("gone.txt"));
    assert!(deleted.new_path.is_none() && deleted.after.is_none());
    assert_eq!(deleted.before.as_ref().unwrap().bytes, b"delete-me\n");
    assert!(!root.join("gone.txt").exists());

    let renamed = call(
        &*edit,
        "e2",
        json!({"input": format!("[move.txt#{move_tag}]\nMV sub/b.txt\n")}),
    );
    assert!(!renamed.is_error, "{}", renamed.text);
    let rename = workspace
        .uncommitted_changes()
        .into_iter()
        .find(|change| change.call_id == "e2")
        .unwrap();
    assert_eq!(rename.kind, ChangeKind::Renamed);
    assert_eq!(rename.old_path.as_deref(), Some("move.txt"));
    assert_eq!(rename.new_path.as_deref(), Some("sub/b.txt"));
    assert_eq!(rename.before.unwrap().bytes, b"moved\n");
    assert_eq!(rename.after.unwrap().bytes, disk(root, "sub/b.txt"));
    assert!(rename.patch.starts_with("--- a/move.txt\n+++ b/sub/b.txt\n"));

    let fresh = call(
        &*edit,
        "e3",
        json!({"input": "[src/new.rs#NEW]\nPUT >$:\n+fn main() {}\n"}),
    );
    assert!(!fresh.is_error, "{}", fresh.text);
    let added = workspace
        .uncommitted_changes()
        .into_iter()
        .find(|change| change.call_id == "e3")
        .unwrap();
    assert_eq!(added.kind, ChangeKind::Added);
    assert_eq!(added.after.unwrap().bytes, disk(root, "src/new.rs"));

    fs::write(root.join("blocker"), b"i am a file\n").unwrap();
    let before_fail = workspace.uncommitted_changes().len();
    let keep_again = call(&*read, "r5", json!({"path": "keep.txt"}));
    let keep_tag = tag_from_read(&keep_again.text);
    let before_bytes = disk(root, "keep.txt");
    let failed = call(
        &*edit,
        "e-fail",
        json!({"input": format!("[keep.txt#{keep_tag}]\nPUT 1.=1:\n+changed\n[blocker/x.txt#NEW]\nPUT >$:\n+x\n")}),
    );
    assert!(failed.is_error, "{}", failed.text);
    assert_eq!(disk(root, "keep.txt"), before_bytes);
    assert!(!root.join("blocker").join("x.txt").exists());
    assert_eq!(workspace.uncommitted_changes().len(), before_fail);
    assert!(
        workspace
            .uncommitted_changes()
            .iter()
            .all(|change| change.call_id != "e-fail")
    );

    let wide = "line\n".repeat(500);
    let big = call(&*write, "w-wide", json!({"path": "wide.txt", "content": wide}));
    assert!(!big.is_error, "{}", big.text);
    let wide_change = workspace
        .uncommitted_changes()
        .into_iter()
        .find(|change| change.call_id == "w-wide")
        .unwrap();
    assert!(wide_change.truncated);
    assert!(wide_change.patch_lines <= 400);
    assert_eq!(wide_change.patch_bytes, wide_change.patch.len());
    assert!(wide_change.added_lines > wide_change.patch_lines);
    assert_eq!(wide_change.after.unwrap().bytes, disk(root, "wide.txt"));

    let rolled = workspace.rollback_call("w1");
    assert_eq!(rolled.len(), 1);
    assert_eq!(rolled[0].kind, ChangeKind::Added);
    assert!(
        root.join("note.txt").exists(),
        "projection rollback does not restore or delete files"
    );
    assert!(
        workspace
            .uncommitted_changes()
            .iter()
            .all(|change| change.call_id != "w1")
    );
}

#[test]
fn session_projects_the_same_call_id() {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(vec![
        Script::new()
            .call("call-9", "write", r#"{"path":"made.txt","content":"hi\n"}"#)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("done").stop(StopReason::EndTurn).build(),
    ]);
    let registry = ModelRegistry::from_toml_str("[models.mock]\nprovider = \"prov\"\n").unwrap();
    let mut config = HostConfig::new(dir.path(), registry, "mock");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    session.prompt("create made.txt").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        match events.try_recv() {
            Ok(SessionEvent::Agent {
                event: AgentEvent::Finished(summary),
                ..
            }) => {
                assert_eq!(summary.reason, FinishReason::Done);
                break;
            }
            Ok(_) => {}
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                assert!(std::time::Instant::now() < deadline, "timed out waiting for the run");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => panic!("session closed"),
        }
    }
    let changes = session.uncommitted_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].call_id, "call-9");
    assert_eq!(changes[0].kind, ChangeKind::Added);
    assert_eq!(changes[0].after.as_ref().unwrap().bytes, disk(dir.path(), "made.txt"));
    let removed = session.rollback_uncommitted("call-9");
    assert_eq!(removed.len(), 1);
    assert!(session.uncommitted_changes().is_empty());
    assert_eq!(disk(dir.path(), "made.txt"), b"hi\n");
    assert!(session.rollback_uncommitted_path("call-9", "made.txt").is_none());
}
