//! Session-level wiring tests for typed local Git integration (PLAN.md §21.3.2).

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use mc_agent::testing::ScriptedProvider;
use mc_runtime::{
    GitCompletedTask, GitError, GitIntegrationPhase, GitPrepareRequest, GitPromoteMethod, GitRecovery, HostConfig,
    Session,
};
use mc_tokens::ModelRegistry;
use tempfile::TempDir;
use tokio::runtime::Runtime;

const REGISTRY: &str = "[models.mock]\nprovider = \"mock\"\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "nul" } else { "/dev/null" })
        .arg("-c")
        .arg("user.name=Test User")
        .arg("-c")
        .arg("user.email=test@example.com")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn session_inspects_prepares_approves_and_promotes_task_branch() {
    let dir = TempDir::new().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join("README.md"), "base\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "init"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);

    git(&repo, &["checkout", "-b", "mc/task/rt-1"]);
    fs::write(repo.join("task.txt"), "from runtime\n").unwrap();
    git(&repo, &["add", "task.txt"]);
    git(&repo, &["commit", "-m", "task commit"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "main"]);

    let provider = ScriptedProvider::new(vec![]);
    let mut config = HostConfig::new(&repo, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let rt = Runtime::new().unwrap();
    let (session, _events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();

    let task = GitCompletedTask {
        task_id: "rt-1".to_owned(),
        base: base.clone(),
        head: head.clone(),
    };
    let inspection = session.inspect_git_task(&task).unwrap();
    assert_eq!(inspection.commits.len(), 1);
    assert!(inspection.task_branch_matches_head);

    let wt = dir.path().join("rt-integrate");
    let candidate = session
        .prepare_git_candidate(GitPrepareRequest::new(task, "main", [head.as_str()]).worktree_path(&wt))
        .unwrap();
    assert_eq!(candidate.phase, GitIntegrationPhase::Prepared);

    let approval = candidate.to_approval().unwrap();
    session.approve_git_candidate(&approval).unwrap();
    let promotion = session.promote_git_candidate(&approval).unwrap();
    assert!(matches!(promotion.method, GitPromoteMethod::FastForward { .. }));
    assert_eq!(
        git(&repo, &["rev-parse", "refs/heads/main"]),
        promotion.promoted.as_str()
    );
    assert!(matches!(
        session.recover_git_operation(&candidate.operation_id).unwrap(),
        GitRecovery::Promoted { .. }
    ));

    rt.block_on(session.shutdown());
    assert!(matches!(
        session.promote_git_candidate(&approval),
        Err(GitError::InvalidRequest(_))
    ));
    assert!(matches!(
        session.recover_git_operation(&candidate.operation_id).unwrap(),
        GitRecovery::Promoted { .. }
    ));
}
