//! Real-Git integration tests for `mc-git` (PLAN.md §21.3.2).
//!
//! Every test runs inside an isolated `tempfile::TempDir` repository with no network access.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use mc_git::{CompletedTask, Error, GitService, InterruptAt, Phase, PrepareRequest, PromoteMethod, Recovery};
use tempfile::TempDir;

struct TestRepo {
    _dir: TempDir,
    root: PathBuf,
    worktrees_dir: PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        Self::new_with_config(true)
    }

    fn new_without_local_identity() -> Self {
        Self::new_with_config(false)
    }

    fn new_with_config(set_identity: bool) -> Self {
        let dir = TempDir::new().expect("create tempdir");
        let root = dir.path().join("repo");
        let worktrees_dir = dir.path().join("worktrees with spaces");
        fs::create_dir_all(&root).expect("create repo dir");
        fs::create_dir_all(&worktrees_dir).expect("create worktrees dir");

        run_git(&root, &["init", "-b", "main"]);
        if set_identity {
            run_git(&root, &["config", "user.name", "Test User"]);
            run_git(&root, &["config", "user.email", "test@example.com"]);
        }

        fs::write(root.join("README.md"), "base line\n").expect("write README");
        run_git(&root, &["add", "README.md"]);
        run_git_with_identity(&root, &["commit", "-m", "initial commit"]);

        Self {
            _dir: dir,
            root,
            worktrees_dir,
        }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn wt_path(&self, name: &str) -> PathBuf {
        self.worktrees_dir.join(name)
    }

    fn git(&self, args: &[&str]) -> String {
        run_git(&self.root, args)
    }

    fn git_at(&self, dir: &Path, args: &[&str]) -> String {
        run_git(dir, args)
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn rev(&self, reference: &str) -> String {
        self.git(&["rev-parse", reference])
    }

    fn commit_file(&self, rel: &str, content: &str, msg: &str) -> String {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(full, content).expect("write file");
        self.git(&["add", rel]);
        run_git_with_identity(&self.root, &["commit", "-m", msg]);
        self.head()
    }
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "nul" } else { "/dev/null" })
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn run_git_with_identity(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "nul" } else { "/dev/null" })
        .arg("-c")
        .arg("user.name=Test Author")
        .arg("-c")
        .arg("user.email=author@example.com")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn inspect_task_is_immutable_and_ignores_dirty_parent_checkout() {
    let repo = TestRepo::new();
    let base = repo.head();

    repo.git(&["checkout", "-b", "mc/task/task-1"]);
    let c1 = repo.commit_file("a.txt", "one\n", "commit one");
    let c2 = repo.commit_file("b.txt", "two\n", "commit two");
    repo.git(&["checkout", "main"]);

    // Dirty the parent checkout with both modified and untracked files.
    fs::write(repo.path().join("README.md"), "dirty parent edit\n").unwrap();
    fs::write(repo.path().join("untracked.txt"), "should not appear\n").unwrap();

    let svc = GitService::open(repo.path()).unwrap();
    let inspection = svc
        .inspect_task(&CompletedTask {
            task_id: "task-1".to_owned(),
            base: base.clone(),
            head: c2.clone(),
        })
        .unwrap();

    assert_eq!(inspection.base.oid.as_str(), base);
    assert_eq!(inspection.head.oid.as_str(), c2);
    assert_eq!(inspection.commits.len(), 2);
    assert_eq!(inspection.commits[0].oid.as_str(), c1);
    assert_eq!(inspection.commits[1].oid.as_str(), c2);
    assert_eq!(inspection.task_branch.as_deref(), Some("refs/heads/mc/task/task-1"));
    assert!(inspection.task_branch_matches_head);
    assert_eq!(inspection.diff.summary.total_files, 2);
    assert!(inspection.diff.files.iter().all(|f| f.path != "untracked.txt"));
    assert!(inspection.diff.files.iter().all(|f| f.path != "README.md"));
}

#[test]
fn prepare_approve_promote_unchecked_out_branch_and_cleanup() {
    let repo = TestRepo::new();
    let base = repo.head();
    repo.git(&["branch", "feature", &base]);

    repo.git(&["checkout", "-b", "mc/task/t-100"]);
    let c1 = repo.commit_file("src/lib.rs", "pub fn a() {}\n", "add a");
    let c2 = repo.commit_file("src/more.rs", "pub fn b() {}\n", "add b");
    repo.git(&["checkout", "main"]);

    let svc = GitService::open(repo.path()).unwrap();
    let wt = repo.wt_path("cand with spaces");
    let candidate = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-100".to_owned(),
                    base: base.clone(),
                    head: c2.clone(),
                },
                "feature",
                [c1.as_str(), c2.as_str()],
            )
            .worktree_path(&wt)
            .check(["status", "--short"])
            .check(["diff", "--stat", &format!("{base}..HEAD")]),
        )
        .unwrap();

    assert_eq!(candidate.phase, Phase::Prepared);
    assert!(candidate.checks_passed);
    assert_eq!(candidate.checks.len(), 2);
    assert_eq!(candidate.worktree, wt);
    assert!(wt.is_dir());
    let cand_oid = candidate.candidate.clone().unwrap();
    assert_eq!(candidate.diff.as_ref().unwrap().summary.total_files, 2);

    // Promote without approval fails.
    let approval = candidate.to_approval().unwrap();
    let err = svc.promote(&approval).unwrap_err();
    assert!(matches!(err, Error::ApprovalMismatch(_)));

    // Tampered approval is rejected.
    let mut bad_approval = approval.clone();
    bad_approval.target_ref = "main".to_owned();
    assert!(matches!(svc.approve(&bad_approval), Err(Error::ApprovalMismatch(_))));

    let mut bad_commits = approval.clone();
    bad_commits.source_commits.reverse();
    assert!(matches!(svc.approve(&bad_commits), Err(Error::ApprovalMismatch(_))));

    // Valid approval then promotion via CompareAndSwap (since `feature` is not checked out).
    let approved = svc.approve(&approval).unwrap();
    assert_eq!(approved.phase, Phase::Approved);
    let promotion = svc.promote(&approval).unwrap();
    assert_eq!(promotion.method, PromoteMethod::CompareAndSwap);
    assert_eq!(promotion.previous.as_str(), base);
    assert_eq!(promotion.promoted, cand_oid);
    assert_eq!(repo.rev("refs/heads/feature"), cand_oid.as_str());

    // Idempotent second promote.
    let again = svc.promote(&approval).unwrap();
    assert_eq!(again, promotion);

    // Cannot abort an already promoted operation.
    assert!(matches!(
        svc.abort(&candidate.operation_id),
        Err(Error::AlreadyPromoted { .. })
    ));

    // Cleanup removes the clean worktree and integrate ref while keeping Promoted status.
    let cleaned = svc.cleanup(&candidate.operation_id).unwrap();
    assert!(cleaned.removed_worktree);
    assert!(cleaned.removed_integrate_ref);
    assert!(!wt.exists());
    assert_eq!(svc.operation(&candidate.operation_id).unwrap().phase, Phase::Promoted);
}

#[test]
fn dirty_checkout_refuses_promotion_until_clean_then_fast_forwards() {
    let repo = TestRepo::new();
    let base = repo.head();
    repo.git(&["checkout", "-b", "mc/task/t-dirty"]);
    let c1 = repo.commit_file("feature.txt", "hello\n", "add feature");
    repo.git(&["checkout", "main"]);

    let svc = GitService::open(repo.path()).unwrap();
    let candidate = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-dirty".to_owned(),
                    base: base.clone(),
                    head: c1.clone(),
                },
                "main",
                [c1.as_str()],
            )
            .worktree_path(repo.wt_path("dirty-check")),
        )
        .unwrap();
    let approval = candidate.to_approval().unwrap();
    svc.approve(&approval).unwrap();

    // 1. Untracked file in checked-out target (`main`).
    let untracked = repo.path().join("notes.tmp");
    fs::write(&untracked, "keep me\n").unwrap();
    let err = svc.promote(&approval).unwrap_err();
    assert!(matches!(err, Error::DirtyCheckout { ref paths, .. } if paths.contains(&"notes.tmp".to_owned())));
    assert_eq!(repo.rev("refs/heads/main"), base);
    assert_eq!(fs::read_to_string(&untracked).unwrap(), "keep me\n");
    fs::remove_file(&untracked).unwrap();

    // 2. Staged change in checked-out target.
    fs::write(repo.path().join("staged.txt"), "staged\n").unwrap();
    repo.git(&["add", "staged.txt"]);
    let err = svc.promote(&approval).unwrap_err();
    assert!(matches!(err, Error::DirtyCheckout { ref paths, .. } if paths.contains(&"staged.txt".to_owned())));
    assert_eq!(repo.rev("refs/heads/main"), base);
    repo.git(&["reset", "HEAD", "staged.txt"]);
    fs::remove_file(repo.path().join("staged.txt")).unwrap();

    // 3. Modified tracked file in checked-out target.
    fs::write(repo.path().join("README.md"), "modified\n").unwrap();
    let err = svc.promote(&approval).unwrap_err();
    assert!(matches!(err, Error::DirtyCheckout { ref paths, .. } if paths.contains(&"README.md".to_owned())));
    repo.git(&["checkout", "--", "README.md"]);

    // 4. Now clean -> fast-forward succeeds.
    let promotion = svc.promote(&approval).unwrap();
    assert!(matches!(promotion.method, PromoteMethod::FastForward { .. }));
    assert_eq!(repo.rev("refs/heads/main"), promotion.promoted.as_str());
    assert_eq!(fs::read_to_string(repo.path().join("feature.txt")).unwrap(), "hello\n");
}

#[test]
fn target_checked_out_in_sibling_worktree_fast_forwards_when_clean() {
    let repo = TestRepo::new();
    let base = repo.head();
    repo.git(&["branch", "release", &base]);
    let sibling = repo.wt_path("sibling release");
    repo.git(&["worktree", "add", sibling.to_str().unwrap(), "release"]);

    repo.git(&["checkout", "-b", "mc/task/t-sib"]);
    let c1 = repo.commit_file("sib.txt", "sibling file\n", "add sibling file");
    repo.git(&["checkout", "main"]);

    let svc = GitService::open(repo.path()).unwrap();
    let candidate = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-sib".to_owned(),
                    base: base.clone(),
                    head: c1.clone(),
                },
                "release",
                [c1.as_str()],
            )
            .worktree_path(repo.wt_path("cand-sib")),
        )
        .unwrap();
    let approval = candidate.to_approval().unwrap();
    svc.approve(&approval).unwrap();

    // Dirty sibling blocks promotion.
    fs::write(sibling.join("untracked_sib.txt"), "dirty\n").unwrap();
    let err = svc.promote(&approval).unwrap_err();
    assert!(matches!(err, Error::DirtyCheckout { .. }));
    fs::remove_file(sibling.join("untracked_sib.txt")).unwrap();

    // Clean sibling fast-forwards.
    let promotion = svc.promote(&approval).unwrap();
    match &promotion.method {
        PromoteMethod::FastForward { checkout } => {
            assert!(checkout.ends_with("sibling release"));
        }
        other => panic!("expected FastForward, got {other:?}"),
    }
    assert_eq!(fs::read_to_string(sibling.join("sib.txt")).unwrap(), "sibling file\n");
    assert_eq!(repo.rev("refs/heads/release"), promotion.promoted.as_str());
}

#[test]
fn source_or_target_movement_invalidates_approval_and_concurrent_promotion_preserves_loser() {
    let repo = TestRepo::new();
    let base = repo.head();

    // Task 1
    repo.git(&["checkout", "-b", "mc/task/t-one"]);
    let t1_c1 = repo.commit_file("one.txt", "1\n", "one");
    repo.git(&["checkout", "main"]);

    // Task 2
    repo.git(&["checkout", "-b", "mc/task/t-two"]);
    let t2_c1 = repo.commit_file("two.txt", "2\n", "two");
    repo.git(&["checkout", "main"]);

    let svc = GitService::open(repo.path()).unwrap();
    let cand1 = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-one".to_owned(),
                    base: base.clone(),
                    head: t1_c1.clone(),
                },
                "main",
                [t1_c1.as_str()],
            )
            .worktree_path(repo.wt_path("op-one")),
        )
        .unwrap();
    let cand2 = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-two".to_owned(),
                    base: base.clone(),
                    head: t2_c1.clone(),
                },
                "main",
                [t2_c1.as_str()],
            )
            .worktree_path(repo.wt_path("op-two")),
        )
        .unwrap();

    let appr1 = cand1.to_approval().unwrap();
    let appr2 = cand2.to_approval().unwrap();
    svc.approve(&appr1).unwrap();
    svc.approve(&appr2).unwrap();

    // Concurrent promotion from the same target SHA: run in two threads.
    let s1 = svc.clone();
    let s2 = svc.clone();
    let a1 = appr1.clone();
    let a2 = appr2.clone();
    let h1 = std::thread::spawn(move || s1.promote(&a1));
    let h2 = std::thread::spawn(move || s2.promote(&a2));
    let r1 = h1.join().unwrap();
    let r2 = h2.join().unwrap();

    let (winner, loser_op, loser_cand) = match (r1, r2) {
        (Ok(p), Err(Error::TargetMoved { .. })) => (p, &cand2.operation_id, cand2.candidate.unwrap()),
        (Err(Error::TargetMoved { .. }), Ok(p)) => (p, &cand1.operation_id, cand1.candidate.unwrap()),
        other => panic!("expected one winner and one TargetMoved, got {other:?}"),
    };
    assert_eq!(repo.rev("refs/heads/main"), winner.promoted.as_str());

    // Losing candidate, its integrate ref, and worktree remain intact, with approval dropped.
    let loser_state = svc.operation(loser_op).unwrap();
    assert_eq!(loser_state.phase, Phase::Prepared);
    assert!(loser_state.approval.is_none());
    assert!(loser_state.worktree.is_dir());
    assert_eq!(repo.rev(&loser_state.integrate_ref), loser_cand.as_str());

    // Now test source movement invalidating approval on a third task.
    let new_base = repo.head();
    repo.git(&["checkout", "-b", "mc/task/t-move"]);
    let tm_c1 = repo.commit_file("move.txt", "v1\n", "v1");
    repo.git(&["checkout", "main"]);

    let cand_move = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-move".to_owned(),
                    base: new_base,
                    head: tm_c1.clone(),
                },
                "main",
                [tm_c1.as_str()],
            )
            .worktree_path(repo.wt_path("op-move")),
        )
        .unwrap();
    let appr_move = cand_move.to_approval().unwrap();
    svc.approve(&appr_move).unwrap();

    // Advance the task branch after approval.
    repo.git(&["checkout", "mc/task/t-move"]);
    let tm_c2 = repo.commit_file("move.txt", "v2\n", "v2");
    repo.git(&["checkout", "main"]);

    let err = svc.promote(&appr_move).unwrap_err();
    assert!(matches!(
        err,
        Error::SourceMoved { ref expected, ref actual } if expected == &tm_c1 && actual == &tm_c2
    ));
    assert!(svc.operation(&cand_move.operation_id).unwrap().approval.is_none());
}

#[test]
fn conflict_after_first_commit_can_be_resolved_and_promoted_or_force_aborted() {
    let repo = TestRepo::new();
    let base = repo.head();
    repo.git(&["checkout", "-b", "mc/task/t-conf"]);
    let c1 = repo.commit_file("clean.txt", "clean first\n", "clean commit");
    let c2 = repo.commit_file("README.md", "task version\n", "conflicting commit");
    let c3 = repo.commit_file("after.txt", "after conflict\n", "third commit");
    repo.git(&["checkout", "main"]);

    // Advance target `main` on README.md so `c2` conflicts after `c1` succeeds.
    let target_tip = repo.commit_file("README.md", "main version\n", "main edit");

    let svc = GitService::open(repo.path()).unwrap();
    let wt = repo.wt_path("conflict-wt");
    let conflict = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-conf".to_owned(),
                    base: base.clone(),
                    head: c3.clone(),
                },
                "main",
                [c1.as_str(), c2.as_str(), c3.as_str()],
            )
            .worktree_path(&wt),
        )
        .unwrap();

    assert_eq!(conflict.phase, Phase::Conflict);
    assert_eq!(conflict.conflicted_paths, vec!["README.md".to_owned()]);
    assert!(conflict.candidate.is_none());
    assert!(wt.is_dir());
    // Target and task branches were not moved.
    assert_eq!(repo.rev("refs/heads/main"), target_tip);
    assert_eq!(repo.rev("refs/heads/mc/task/t-conf"), c3);

    // Strict abort refuses while unresolved.
    assert!(matches!(
        svc.abort(&conflict.operation_id),
        Err(Error::UnresolvedWorktree { .. })
    ));

    // Resolving before staging still reports Phase::Conflict.
    let still = svc.resolve(&conflict.operation_id).unwrap();
    assert_eq!(still.phase, Phase::Conflict);

    // Resolve README.md, stage it (leaving CHERRY_PICK_HEAD), then call `resolve`.
    fs::write(wt.join("README.md"), "merged version\n").unwrap();
    repo.git_at(&wt, &["add", "README.md"]);
    let prepared = svc.resolve(&conflict.operation_id).unwrap();
    assert_eq!(prepared.phase, Phase::Prepared);
    assert!(prepared.conflicted_paths.is_empty());
    assert!(prepared.candidate.is_some());
    assert_eq!(fs::read_to_string(wt.join("clean.txt")).unwrap(), "clean first\n");
    assert_eq!(fs::read_to_string(wt.join("after.txt")).unwrap(), "after conflict\n");

    let approval = prepared.to_approval().unwrap();
    svc.approve(&approval).unwrap();
    let promoted = svc.promote(&approval).unwrap();
    assert_eq!(repo.rev("refs/heads/main"), promoted.promoted.as_str());
    assert_eq!(
        fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "merged version\n"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("after.txt")).unwrap(),
        "after conflict\n"
    );

    // Second conflict scenario: explicit force_abort abandons without touching target or task branch.
    let base2 = repo.head();
    repo.git(&["checkout", "-b", "mc/task/t-conf-abort"]);
    let tc = repo.commit_file("README.md", "task conflict 2\n", "conflict 2");
    repo.git(&["checkout", "main"]);
    let main_tip = repo.commit_file("README.md", "main conflict 2\n", "main 2");

    let wt2 = repo.wt_path("conflict-abort-wt");
    let c2_cand = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-conf-abort".to_owned(),
                    base: base2,
                    head: tc.clone(),
                },
                "main",
                [tc.as_str()],
            )
            .worktree_path(&wt2),
        )
        .unwrap();
    assert_eq!(c2_cand.phase, Phase::Conflict);
    let report = svc.force_abort(&c2_cand.operation_id).unwrap();
    assert!(report.removed_worktree);
    assert!(!wt2.exists());
    assert_eq!(repo.rev("refs/heads/main"), main_tip);
    assert_eq!(repo.rev("refs/heads/mc/task/t-conf-abort"), tc);
    assert_eq!(svc.operation(&c2_cand.operation_id).unwrap().phase, Phase::Abandoned);
}

#[test]
fn interruption_and_restart_recovery_do_not_reapply_commits() {
    let repo = TestRepo::new();
    let base = repo.head();
    repo.git(&["checkout", "-b", "mc/task/t-rec"]);
    let c1 = repo.commit_file("rec.txt", "recovered\n", "rec commit");
    repo.git(&["checkout", "main"]);

    let wt = repo.wt_path("rec-wt");
    let req = || {
        PrepareRequest::new(
            CompletedTask {
                task_id: "t-rec".to_owned(),
                base: base.clone(),
                head: c1.clone(),
            },
            "main",
            [c1.as_str()],
        )
        .worktree_path(&wt)
        .request_id("req-rec-1")
    };

    // 1. Interrupt BeforeWorktree.
    let svc_bw = GitService::open(repo.path())
        .unwrap()
        .interrupt_at(InterruptAt::BeforeWorktree);
    let op_id = match svc_bw.prepare(req()).unwrap_err() {
        Error::Interrupted {
            operation,
            at: InterruptAt::BeforeWorktree,
        } => operation,
        other => panic!("expected BeforeWorktree interrupt, got {other:?}"),
    };
    assert!(!wt.exists());
    let plain = GitService::open(repo.path()).unwrap();
    assert!(plain.list_operations().unwrap().contains(&op_id));
    assert!(matches!(
        plain.recover(&op_id).unwrap(),
        Recovery::Pending(c) if c.phase == Phase::Reserved
    ));

    // 2. Resume with AfterWorktree interrupt.
    let svc_aw = GitService::open(repo.path())
        .unwrap()
        .interrupt_at(InterruptAt::AfterWorktree);
    let err = svc_aw.prepare(req()).unwrap_err();
    assert!(matches!(
        err,
        Error::Interrupted {
            at: InterruptAt::AfterWorktree,
            ..
        }
    ));
    assert!(wt.is_dir());
    assert!(matches!(
        plain.recover(&op_id).unwrap(),
        Recovery::Pending(c) if c.phase == Phase::WorktreeReady
    ));

    // 3. Complete preparation with same request_id.
    let prepared = plain.prepare(req()).unwrap();
    assert_eq!(prepared.operation_id, op_id);
    assert_eq!(prepared.phase, Phase::Prepared);
    let approval = prepared.to_approval().unwrap();
    plain.approve(&approval).unwrap();

    // 4. Interrupt BeforePromote.
    let svc_bp = GitService::open(repo.path())
        .unwrap()
        .interrupt_at(InterruptAt::BeforePromote);
    let err = svc_bp.promote(&approval).unwrap_err();
    assert!(matches!(
        err,
        Error::Interrupted {
            at: InterruptAt::BeforePromote,
            ..
        }
    ));
    assert_eq!(repo.rev("refs/heads/main"), base);
    assert!(matches!(
        plain.recover(&op_id).unwrap(),
        Recovery::Pending(c) if c.phase == Phase::Approved
    ));

    // 5. Interrupt AfterPromote (target ref already moved!).
    let svc_ap = GitService::open(repo.path())
        .unwrap()
        .interrupt_at(InterruptAt::AfterPromote);
    let err = svc_ap.promote(&approval).unwrap_err();
    assert!(matches!(
        err,
        Error::Interrupted {
            at: InterruptAt::AfterPromote,
            ..
        }
    ));
    assert_eq!(repo.rev("refs/heads/main"), approval.candidate.as_str());

    // Recovery finishes the journal without applying commits again.
    let rec = plain.recover(&op_id).unwrap();
    match rec {
        Recovery::Promoted {
            promotion,
            checkout_clean,
        } => {
            assert_eq!(promotion.promoted, approval.candidate);
            assert_eq!(checkout_clean, Some(true));
        }
        other => panic!("expected Recovery::Promoted, got {other:?}"),
    }
    // Only 1 new commit on main above base!
    let count = repo.git(&["rev-list", "--count", &format!("{base}..HEAD")]);
    assert_eq!(count, "1");
}

#[test]
fn validation_rejects_bad_refs_checks_commits_and_duplicate_requests() {
    let repo = TestRepo::new();
    let base = repo.head();
    let outside = repo.commit_file("outside.txt", "out\n", "outside commit");

    repo.git(&["checkout", "-b", "mc/task/t-val"]);
    let c1 = repo.commit_file("v1.txt", "v1\n", "v1");
    let c2 = repo.commit_file("v2.txt", "v2\n", "v2");
    repo.git(&["checkout", "main"]);

    let svc = GitService::open(repo.path()).unwrap();
    let task = CompletedTask {
        task_id: "t-val".to_owned(),
        base: outside.clone(),
        head: c2.clone(),
    };

    // Not in range.
    assert!(matches!(
        svc.prepare(PrepareRequest::new(task.clone(), "main", [base.as_str()])),
        Err(Error::NotInRange { .. })
    ));

    // Duplicate commit.
    assert!(matches!(
        svc.prepare(PrepareRequest::new(task.clone(), "main", [c1.as_str(), c1.as_str()])),
        Err(Error::DuplicateCommit { .. })
    ));

    // Non-read-only or dangerous check rejected.
    assert!(matches!(
        svc.prepare(PrepareRequest::new(task.clone(), "main", [c1.as_str()]).check(["commit", "-m", "x"])),
        Err(Error::CheckRejected { .. })
    ));
    assert!(matches!(
        svc.prepare(PrepareRequest::new(task.clone(), "main", [c1.as_str()]).check(["diff", "--output=/tmp/x"])),
        Err(Error::CheckRejected { .. })
    ));

    // Remote-tracking target rejected.
    repo.git(&["update-ref", "refs/remotes/origin/main", &outside]);
    assert!(matches!(
        svc.prepare(PrepareRequest::new(
            task.clone(),
            "refs/remotes/origin/main",
            [c1.as_str()]
        )),
        Err(Error::InvalidRef { .. })
    ));

    // Occupied worktree path rejected.
    let occupied = repo.wt_path("occupied");
    fs::create_dir_all(&occupied).unwrap();
    assert!(matches!(
        svc.prepare(PrepareRequest::new(task.clone(), "main", [c1.as_str()]).worktree_path(&occupied)),
        Err(Error::OccupiedPath { .. })
    ));

    // Duplicate request_id: identical inputs return same operation; differing inputs fail.
    let wt = repo.wt_path("dedup");
    let first = svc
        .prepare(
            PrepareRequest::new(task.clone(), "main", [c2.as_str()])
                .worktree_path(&wt)
                .request_id("dup-1"),
        )
        .unwrap();
    let second = svc
        .prepare(
            PrepareRequest::new(task.clone(), "main", [c2.as_str()])
                .worktree_path(&wt)
                .request_id("dup-1"),
        )
        .unwrap();
    assert_eq!(first.operation_id, second.operation_id);

    let mismatched = svc.prepare(
        PrepareRequest::new(task, "main", [c1.as_str()])
            .worktree_path(&wt)
            .request_id("dup-1"),
    );
    assert!(matches!(mismatched, Err(Error::DuplicateRequest { .. })));
}

#[test]
fn host_git_ignores_repo_hooks_and_works_without_local_user_identity() {
    let repo = TestRepo::new_without_local_identity();
    let base = repo.head();

    run_git_with_identity(repo.path(), &["checkout", "-b", "mc/task/t-hooks"]);
    let c1 = repo.commit_file("hooked.txt", "safe\n", "commit without repo identity");
    run_git_with_identity(repo.path(), &["checkout", "main"]);

    // Install failing hooks in the repository to verify core.hooksPath overrides them.
    let hooks_dir = repo.path().join(".git").join("hooks");
    fs::create_dir_all(&hooks_dir).unwrap();
    for hook in ["post-checkout", "pre-commit", "post-merge"] {
        fs::write(hooks_dir.join(hook), "#!/bin/sh\nexit 1\n").unwrap();
    }

    let svc = GitService::open(repo.path()).unwrap();
    let cand = svc
        .prepare(
            PrepareRequest::new(
                CompletedTask {
                    task_id: "t-hooks".to_owned(),
                    base,
                    head: c1.clone(),
                },
                "main",
                [c1.as_str()],
            )
            .worktree_path(repo.wt_path("hooks-wt")),
        )
        .unwrap();
    assert_eq!(cand.phase, Phase::Prepared);
    let approval = cand.to_approval().unwrap();
    svc.approve(&approval).unwrap();
    let promoted = svc.promote(&approval).unwrap();
    assert_eq!(repo.rev("refs/heads/main"), promoted.promoted.as_str());
}
