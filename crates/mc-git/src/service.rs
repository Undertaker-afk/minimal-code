//! State machine for candidate preparation and approval-bound promotion.
//!
//! Mutation order is fixed: journal the intent, then run Git, then journal the
//! observed result. Recovery never cherry-picks and never updates a ref that
//! already names the approved candidate.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use mc_review::{CommitOid, ReviewRequest, review_commits};

use crate::error::{Error, Result};
use crate::git::Git;
use crate::journal::{self, Record, Reservation};
use crate::types::{
    AbortReport, Approval, Candidate, CheckResult, CompletedTask, InterruptAt, OperationId, Phase, PrepareRequest,
    PromoteMethod, Promotion, Recovery, SourceCommit, TaskInspection, parse_oid, require_token,
};

const EXCERPT: usize = 4_000;

/// Repository-scoped host Git service.
///
/// Task workspaces still come from `mc-runtime`'s detached worktree helper.
/// This service is the integration half of PLAN.md §21.3.2: it prepares a
/// candidate in a separate worktree and promotes it only after an explicit
/// approval. It does not push, and it does not reset or clean a checkout.
#[derive(Clone, Debug)]
pub struct GitService {
    repo: PathBuf,
    common: PathBuf,
    git: Git,
    interrupt: Option<InterruptAt>,
}

impl GitService {
    /// Opens a non-bare local repository. Linked worktrees share one journal
    /// under the Git common directory.
    pub fn open(repo: impl AsRef<Path>) -> Result<Self> {
        let hooks = std::env::temp_dir().join("mc-integrate-no-hooks");
        fs::create_dir_all(&hooks)?;
        let git = Git::new(hooks);
        let (repo, common) = git.repo_identity(repo.as_ref())?;
        let service = Self {
            repo,
            common,
            git,
            interrupt: None,
        };
        fs::create_dir_all(service.root())?;
        Ok(service)
    }

    /// Stops at `at` after the journal records the intent for that step.
    pub fn interrupt_at(mut self, at: InterruptAt) -> Self {
        self.interrupt = Some(at);
        self
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// Resolves `task.base` and `task.head` to commits and lists the range.
    pub fn inspect_task(&self, task: &CompletedTask) -> Result<TaskInspection> {
        require_token("task id", &task.task_id)?;
        let diff = review_commits(&ReviewRequest::new(&self.repo, &task.base, &task.head))?;
        let base = diff.revisions.base.clone();
        let head = diff.revisions.head.clone();
        let commits = self
            .git
            .log_range(&self.repo, base.oid.as_str(), head.oid.as_str())?
            .into_iter()
            .map(|(oid, parents, summary)| SourceCommit { oid, parents, summary })
            .collect();
        let branch_name = task_branch(&task.task_id);
        let (task_branch, task_branch_oid, task_branch_matches_head) =
            if self.git.ref_exists(&self.repo, &branch_name)? {
                let oid = self.git.resolve_commit(&self.repo, &branch_name)?;
                let matches = oid == head.oid;
                (Some(branch_name), Some(oid), matches)
            } else {
                (None, None, false)
            };
        Ok(TaskInspection {
            task_id: task.task_id.clone(),
            base,
            head,
            merge_base: diff.revisions.merge_base.clone(),
            commits,
            task_branch,
            task_branch_oid,
            task_branch_matches_head,
            diff,
        })
    }

    /// Cherry-picks the selected commits onto the current target in a new worktree.
    ///
    /// A conflict returns a [`Candidate`] in [`Phase::Conflict`] and leaves that
    /// worktree on disk. The target ref and the task branch are not moved.
    pub fn prepare(&self, request: PrepareRequest) -> Result<Candidate> {
        let spec = self.spec(request)?;
        let reserved = self.reserve(&spec)?;
        let _lock = journal::lock_file(self.op_lock(&reserved.operation_id))?;
        let mut record = if self.op_path(&reserved.operation_id).is_file() {
            let op_id = OperationId::from_stored(&reserved.operation_id)?;
            let existing = self.load_id(&op_id)?;
            self.same_inputs(&existing, &reserved)?;
            existing
        } else {
            let record = Record {
                operation_id: reserved.operation_id.clone(),
                request_id: spec.request_id.clone(),
                phase: Phase::Reserved,
                task_id: spec.task_id.clone(),
                task_branch: spec.task_branch.clone(),
                target_ref: spec.target_ref.clone(),
                expected_target: spec.expected_target.clone(),
                task_base: spec.task_base.clone(),
                task_head: spec.task_head.clone(),
                source_commits: spec.source_commits.clone(),
                next_commit: 0,
                last_head: None,
                worktree: reserved.worktree.clone(),
                integrate_ref: integrate_ref(&reserved.operation_id),
                candidate: None,
                conflicted_paths: Vec::new(),
                planned_checks: spec.checks.iter().map(|check| check.args.clone()).collect(),
                checks: Vec::new(),
                approved: false,
                ref_updated: false,
                method: None,
                limits: spec.limits.clone(),
            };
            self.save(&record)?;
            record
        };
        self.drive(&mut record)
    }

    /// Records an approval when every bound field still matches the candidate and the live target.
    pub fn approve(&self, approval: &Approval) -> Result<Candidate> {
        let _lock = journal::lock_file(self.op_lock(approval.operation_id.as_str()))?;
        let mut record = self.load_id(&approval.operation_id)?;
        self.bind(approval, &record)?;
        if record.phase != Phase::Prepared {
            return Err(Error::ApprovalMismatch(format!("operation is {:?}", record.phase)));
        }
        if !checks_passed(&record.checks) {
            return Err(Error::ChecksFailed {
                operation: approval.operation_id.clone(),
            });
        }
        self.ensure_live(&mut record)?;
        record.approved = true;
        record.phase = Phase::Approved;
        self.save(&record)?;
        self.view(&record)
    }

    /// Moves the target to the approved candidate.
    ///
    /// A checked-out branch is fast-forwarded in that checkout when the index
    /// and worktree are clean. Any other local branch is compare-and-swapped.
    /// A dirty checkout or a moved target leaves the candidate in place.
    pub fn promote(&self, approval: &Approval) -> Result<Promotion> {
        let _lock = journal::lock_file(self.op_lock(approval.operation_id.as_str()))?;
        let mut record = self.load_id(&approval.operation_id)?;
        self.bind(approval, &record)?;
        let candidate = self.candidate_oid(&record)?;
        if record.phase == Phase::Promoted {
            return self.already_promoted(&record, &candidate);
        }
        if record.phase == Phase::Promoting {
            if record.ref_updated {
                return self.finish_recorded(&mut record, &candidate);
            }
            let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
            if actual == candidate {
                return self.finish_recorded(&mut record, &candidate);
            }
        }
        if !record.approved || !matches!(record.phase, Phase::Approved | Phase::Promoting) {
            return Err(Error::ApprovalMismatch("operation is not approved".to_owned()));
        }
        self.ensure_live(&mut record)?;
        if !self
            .git
            .is_ancestor(&self.repo, &record.expected_target, candidate.as_str())?
        {
            return Err(Error::NotFastForward {
                target: record.expected_target.clone(),
                candidate: candidate.to_string(),
            });
        }

        let _target = journal::lock_file(self.target_lock(&record.target_ref))?;
        self.ensure_live(&mut record)?;
        let checkout = self.git.checkout_of(&self.repo, &record.target_ref)?;
        record.method = Some(match &checkout {
            Some(entry) => PromoteMethod::FastForward {
                checkout: entry.path.clone(),
            },
            None => PromoteMethod::CompareAndSwap,
        });
        record.phase = Phase::Promoting;
        record.ref_updated = false;
        self.save(&record)?;
        if self.interrupt == Some(InterruptAt::BeforePromote) {
            return Err(Error::Interrupted {
                operation: approval.operation_id.clone(),
                at: InterruptAt::BeforePromote,
            });
        }

        if let Some(entry) = checkout {
            let status = self.git.status(&entry.path)?;
            if !status.is_empty() {
                record.phase = Phase::Approved;
                record.method = None;
                self.save(&record)?;
                return Err(Error::DirtyCheckout {
                    checkout: entry.path,
                    paths: status.into_iter().take(50).map(|entry| entry.path).collect(),
                });
            }
            let head = self.git.resolve_commit(&entry.path, "HEAD")?;
            let expected = record.expected_target.clone();
            if head.as_str() != expected {
                self.invalidate(&mut record, &expected, head.as_str())?;
            }
            if let Err(error) = self.git.fast_forward(&entry.path, candidate.as_str()) {
                return self.mutation_failed(&mut record, &candidate, error);
            }
        } else if let Err(error) = self.git.compare_and_swap(
            &self.repo,
            &record.target_ref,
            candidate.as_str(),
            &record.expected_target,
        ) {
            return self.mutation_failed(&mut record, &candidate, error);
        }

        let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
        if actual != candidate {
            return Err(Error::Inconsistent {
                operation: approval.operation_id.clone(),
                detail: format!("target is `{actual}` after promotion, expected `{candidate}`"),
            });
        }
        record.ref_updated = true;
        self.save(&record)?;
        if self.interrupt == Some(InterruptAt::AfterPromote) {
            return Err(Error::Interrupted {
                operation: approval.operation_id.clone(),
                at: InterruptAt::AfterPromote,
            });
        }
        record.phase = Phase::Promoted;
        self.save(&record)?;
        self.promotion_from(&record, &candidate)
    }

    /// Compares the journal with the live target. Does not cherry-pick or update refs.
    pub fn recover(&self, operation: &OperationId) -> Result<Recovery> {
        let _lock = journal::lock_file(self.op_lock(operation.as_str()))?;
        let mut record = self.load_id(operation)?;
        match record.phase {
            Phase::Promoting => {
                let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
                let Some(candidate) = record.candidate.as_deref().map(parse_oid).transpose()? else {
                    return Err(Error::Inconsistent {
                        operation: operation.clone(),
                        detail: "promotion has no candidate".to_owned(),
                    });
                };
                if actual == candidate {
                    record.phase = Phase::Promoted;
                    record.ref_updated = true;
                    self.save(&record)?;
                    let promotion = self.promotion_from(&record, &candidate)?;
                    let checkout_clean = self.checkout_clean(&record, &candidate)?;
                    return Ok(Recovery::Promoted {
                        promotion,
                        checkout_clean,
                    });
                }
                if actual.as_str() == record.expected_target && !record.ref_updated {
                    record.phase = Phase::Approved;
                    self.save(&record)?;
                    return Ok(Recovery::Pending(self.view(&record)?));
                }
                Ok(Recovery::TargetMoved {
                    expected: parse_oid(&record.expected_target)?,
                    actual,
                    candidate: Some(candidate),
                })
            }
            Phase::Promoted => {
                let candidate = self.candidate_oid(&record)?;
                let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
                if actual != candidate {
                    return Ok(Recovery::TargetMoved {
                        expected: candidate.clone(),
                        actual,
                        candidate: Some(candidate),
                    });
                }
                let promotion = self.promotion_from(&record, &candidate)?;
                let checkout_clean = self.checkout_clean(&record, &candidate)?;
                Ok(Recovery::Promoted {
                    promotion,
                    checkout_clean,
                })
            }
            Phase::Conflict => Ok(Recovery::Conflict(self.view(&record)?)),
            Phase::Approved | Phase::Prepared | Phase::WorktreeReady | Phase::Reserved => {
                Ok(Recovery::Pending(self.view(&record)?))
            }
            Phase::Abandoned => Ok(Recovery::Idle(self.view(&record)?)),
        }
    }

    /// Drops a clean, unpromoted candidate worktree and its integrate ref.
    ///
    /// A conflicted or otherwise dirty worktree is kept. The target ref and the
    /// task branch are left untouched in every case.
    pub fn abort(&self, operation: &OperationId) -> Result<AbortReport> {
        self.abort_inner(operation, false)
    }

    /// Explicitly abandons an unpromoted candidate, forcing removal of a
    /// conflicted or dirty integration worktree.
    ///
    /// Still refuses promoted or in-flight operations, and never touches the
    /// target ref or the task branch.
    pub fn force_abort(&self, operation: &OperationId) -> Result<AbortReport> {
        self.abort_inner(operation, true)
    }

    fn abort_inner(&self, operation: &OperationId, force: bool) -> Result<AbortReport> {
        let _lock = journal::lock_file(self.op_lock(operation.as_str()))?;
        let mut record = self.load_id(operation)?;
        if record.phase == Phase::Promoted || record.ref_updated {
            return Err(Error::AlreadyPromoted {
                operation: operation.clone(),
            });
        }
        if record.phase == Phase::Promoting {
            return Err(Error::Busy {
                operation: operation.clone(),
            });
        }
        if record.worktree.exists() && !force {
            let status = self.git.status(&record.worktree)?;
            if !status.is_empty() {
                return Err(Error::UnresolvedWorktree {
                    operation: operation.clone(),
                    paths: status.into_iter().take(50).map(|entry| entry.path).collect(),
                });
            }
        }
        let mut removed_worktree = false;
        if record.worktree.exists() {
            if force {
                self.git.remove_worktree_force(&self.repo, &record.worktree)?;
            } else {
                self.git.remove_worktree(&self.repo, &record.worktree)?;
            }
            removed_worktree = true;
        }
        let mut removed_integrate_ref = false;
        if self.git.ref_exists(&self.repo, &record.integrate_ref)? {
            let oid = self.git.resolve_commit(&self.repo, &record.integrate_ref)?;
            self.git.delete_ref(&self.repo, &record.integrate_ref, oid.as_str())?;
            removed_integrate_ref = true;
        }
        record.phase = Phase::Abandoned;
        record.approved = false;
        record.conflicted_paths.clear();
        self.save(&record)?;
        Ok(AbortReport {
            operation_id: operation.clone(),
            removed_worktree,
            removed_integrate_ref,
        })
    }

    /// Removes a clean integration worktree and its `mc/integrate/<id>` ref
    /// after promotion (or abandonment), without altering the promoted state.
    pub fn cleanup(&self, operation: &OperationId) -> Result<AbortReport> {
        let _lock = journal::lock_file(self.op_lock(operation.as_str()))?;
        let record = self.load_id(operation)?;
        if record.phase == Phase::Promoting {
            return Err(Error::Busy {
                operation: operation.clone(),
            });
        }
        if !matches!(record.phase, Phase::Promoted | Phase::Abandoned) {
            return Err(Error::InvalidRequest(format!(
                "operation `{operation}` is {:?}; abort it before cleaning up",
                record.phase
            )));
        }
        if record.worktree.exists() {
            let status = self.git.status(&record.worktree)?;
            if !status.is_empty() {
                return Err(Error::UnresolvedWorktree {
                    operation: operation.clone(),
                    paths: status.into_iter().take(50).map(|entry| entry.path).collect(),
                });
            }
        }
        let mut removed_worktree = false;
        if record.worktree.exists() {
            self.git.remove_worktree(&self.repo, &record.worktree)?;
            removed_worktree = true;
        }
        let mut removed_integrate_ref = false;
        if self.git.ref_exists(&self.repo, &record.integrate_ref)? {
            let oid = self.git.resolve_commit(&self.repo, &record.integrate_ref)?;
            self.git.delete_ref(&self.repo, &record.integrate_ref, oid.as_str())?;
            removed_integrate_ref = true;
        }
        Ok(AbortReport {
            operation_id: operation.clone(),
            removed_worktree,
            removed_integrate_ref,
        })
    }

    /// Resumes an operation paused in [`Phase::Conflict`] after the caller has
    /// resolved conflicts in the integration worktree.
    ///
    /// If conflicted files remain, stays in [`Phase::Conflict`] with updated
    /// paths. Once the current commit is resolved (either staged with
    /// `CHERRY_PICK_HEAD` or already committed cleanly), any remaining
    /// `source_commits` are cherry-picked in order and the candidate transitions
    /// to [`Phase::Prepared`] for review and approval.
    pub fn resolve(&self, operation: &OperationId) -> Result<Candidate> {
        let _lock = journal::lock_file(self.op_lock(operation.as_str()))?;
        let mut record = self.load_id(operation)?;
        match record.phase {
            Phase::Conflict => {}
            Phase::Prepared | Phase::Approved | Phase::Promoted => return self.view(&record),
            Phase::Promoting => {
                return Err(Error::Busy {
                    operation: operation.clone(),
                });
            }
            Phase::Abandoned => {
                return Err(Error::InvalidRequest(format!("operation `{operation}` was abandoned")));
            }
            Phase::Reserved | Phase::WorktreeReady => {
                return self.drive(&mut record);
            }
        }
        if !record.worktree.exists() {
            return Err(Error::Inconsistent {
                operation: operation.clone(),
                detail: "conflict worktree is missing from disk".to_owned(),
            });
        }
        let status = self.git.status(&record.worktree)?;
        let conflicts: Vec<String> = status
            .iter()
            .filter(|entry| entry.conflicted())
            .map(|entry| entry.path.clone())
            .collect();
        if !conflicts.is_empty() {
            record.conflicted_paths = conflicts;
            self.save(&record)?;
            return self.view(&record);
        }

        let in_cherry_pick = self.git.ref_exists(&record.worktree, "CHERRY_PICK_HEAD")?;
        if in_cherry_pick {
            let dirty: Vec<String> = status
                .iter()
                .filter(|entry| entry.xy[1] != b' ' || entry.xy == *b"??")
                .map(|entry| entry.path.clone())
                .collect();
            if !dirty.is_empty() {
                return Err(Error::DirtyCheckout {
                    checkout: record.worktree.clone(),
                    paths: dirty.into_iter().take(50).collect(),
                });
            }
            let out = if self.git.has_staged_changes(&record.worktree)? {
                self.git.cherry_pick_continue(&record.worktree)?
            } else {
                self.git.cherry_pick_skip(&record.worktree)?
            };
            if !out.status.success() {
                return Err(self.git.fail(&["cherry-pick", "--continue"], &out));
            }
            record.next_commit = record.next_commit.saturating_add(1);
            record.last_head = Some(self.git.resolve_commit(&record.worktree, "HEAD")?.to_string());
            record.conflicted_paths.clear();
            record.phase = Phase::WorktreeReady;
            self.save(&record)?;
            return self.apply_commits(&mut record);
        }

        if !status.is_empty() {
            return Err(Error::DirtyCheckout {
                checkout: record.worktree.clone(),
                paths: status.into_iter().take(50).map(|entry| entry.path).collect(),
            });
        }
        let expected_before = record.last_head.as_deref().unwrap_or(&record.expected_target);
        let head = self.git.resolve_commit(&record.worktree, "HEAD")?;
        if head.as_str() == expected_before {
            return Err(Error::Inconsistent {
                operation: operation.clone(),
                detail: "cherry-pick state is missing and HEAD did not advance".to_owned(),
            });
        }
        record.next_commit = record.next_commit.saturating_add(1);
        record.last_head = Some(head.to_string());
        record.conflicted_paths.clear();
        record.phase = Phase::WorktreeReady;
        self.save(&record)?;
        self.apply_commits(&mut record)
    }

    /// Lists all journaled operation IDs for this repository, sorted lexicographically.
    pub fn list_operations(&self) -> Result<Vec<OperationId>> {
        let dir = self.root().join("operations");
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                ids.push(OperationId::from_stored(stem)?);
            }
        }
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        Ok(ids)
    }

    /// Loads the journaled candidate and refreshes the diff from Git objects.
    pub fn operation(&self, operation: &OperationId) -> Result<Candidate> {
        let _lock = journal::lock_file(self.op_lock(operation.as_str()))?;
        let record = self.load_id(operation)?;
        self.view(&record)
    }

    fn spec(&self, request: PrepareRequest) -> Result<Spec> {
        require_token("task id", &request.task.task_id)?;
        if let Some(id) = &request.request_id {
            require_token("request id", id)?;
        }
        if request.source_commits.is_empty() {
            return Err(Error::InvalidRequest("select at least one commit".to_owned()));
        }
        if request.source_commits.len() > 128 {
            return Err(Error::InvalidRequest(
                "at most 128 commits can be integrated at once".to_owned(),
            ));
        }
        for check in &request.checks {
            self.git.validate_check(&check.args)?;
        }
        if let Some(path) = &request.worktree_path
            && !path.is_absolute()
        {
            return Err(Error::InvalidRequest("worktree_path must be absolute".to_owned()));
        }
        let inspection = self.inspect_task(&request.task)?;
        if inspection.task_branch.is_some() && !inspection.task_branch_matches_head {
            return Err(Error::SourceMoved {
                expected: inspection.head.oid.to_string(),
                actual: inspection
                    .task_branch_oid
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            });
        }
        let mut allowed = HashSet::new();
        for commit in &inspection.commits {
            allowed.insert(commit.oid.clone());
        }
        let mut seen = HashSet::new();
        let mut source_commits = Vec::new();
        for raw in &request.source_commits {
            let oid = self.git.resolve_commit(&self.repo, raw)?;
            if !allowed.contains(&oid) {
                return Err(Error::NotInRange {
                    commit: oid.to_string(),
                });
            }
            if !seen.insert(oid.clone()) {
                return Err(Error::DuplicateCommit {
                    commit: oid.to_string(),
                });
            }
            let parents = inspection
                .commits
                .iter()
                .find(|commit| commit.oid == oid)
                .map(|commit| commit.parents.len())
                .unwrap_or(0);
            if parents > 1 {
                return Err(Error::MergeCommit {
                    commit: oid.to_string(),
                });
            }
            source_commits.push(oid.to_string());
        }
        let target_ref = self.git.canonical_branch(&self.repo, &request.target_ref)?;
        let expected_target = self.git.resolve_commit(&self.repo, &target_ref)?;
        Ok(Spec {
            request_id: request.request_id,
            task_id: request.task.task_id,
            task_branch: inspection.task_branch,
            task_base: inspection.base.oid.to_string(),
            task_head: inspection.head.oid.to_string(),
            target_ref,
            expected_target: expected_target.to_string(),
            source_commits,
            worktree_path: request.worktree_path,
            checks: request.checks,
            limits: request.limits,
        })
    }

    fn reserve(&self, spec: &Spec) -> Result<Reservation> {
        if let Some(request_id) = &spec.request_id {
            let path = self.request_path(request_id);
            if path.is_file() {
                return self.matched_reservation(spec, &path);
            }
            let operation_id = OperationId::generate();
            let reservation = self.reservation_for(spec, &operation_id);
            if journal::create_new_json(&path, &reservation)? {
                return Ok(reservation);
            }
            return self.matched_reservation(spec, &path);
        }
        let operation_id = OperationId::generate();
        Ok(self.reservation_for(spec, &operation_id))
    }

    fn matched_reservation(&self, spec: &Spec, path: &Path) -> Result<Reservation> {
        let stored: Reservation = journal::read_json(path)?;
        if stored.task_id != spec.task_id
            || stored.task_base != spec.task_base
            || stored.task_head != spec.task_head
            || stored.target_ref != spec.target_ref
            || stored.expected_target != spec.expected_target
            || stored.source_commits != spec.source_commits
        {
            return Err(Error::DuplicateRequest {
                request_id: spec.request_id.clone().unwrap_or_default(),
                reason: "the reserved operation has different inputs".to_owned(),
            });
        }
        if let Some(path) = &spec.worktree_path {
            if stored.explicit_worktree {
                if !same_path(path, &stored.worktree) {
                    return Err(Error::DuplicateRequest {
                        request_id: spec.request_id.clone().unwrap_or_default(),
                        reason: "the reserved operation uses a different worktree path".to_owned(),
                    });
                }
            } else {
                return Err(Error::DuplicateRequest {
                    request_id: spec.request_id.clone().unwrap_or_default(),
                    reason: "the reserved operation uses the default worktree path".to_owned(),
                });
            }
        }
        Ok(stored)
    }

    fn reservation_for(&self, spec: &Spec, operation_id: &OperationId) -> Reservation {
        let explicit_worktree = spec.worktree_path.is_some();
        let worktree = spec
            .worktree_path
            .clone()
            .unwrap_or_else(|| default_worktree(operation_id));
        Reservation {
            operation_id: operation_id.as_str().to_owned(),
            task_id: spec.task_id.clone(),
            task_base: spec.task_base.clone(),
            task_head: spec.task_head.clone(),
            target_ref: spec.target_ref.clone(),
            expected_target: spec.expected_target.clone(),
            source_commits: spec.source_commits.clone(),
            worktree,
            explicit_worktree,
        }
    }

    fn drive(&self, record: &mut Record) -> Result<Candidate> {
        match record.phase {
            Phase::Prepared
            | Phase::Conflict
            | Phase::Approved
            | Phase::Promoted
            | Phase::Abandoned
            | Phase::Promoting => self.view(record),
            Phase::Reserved => {
                if self.interrupt == Some(InterruptAt::BeforeWorktree) && !record.worktree.exists() {
                    return Err(self.interrupted(record, InterruptAt::BeforeWorktree)?);
                }
                self.ensure_worktree(record)?;
                record.phase = Phase::WorktreeReady;
                self.save(record)?;
                if self.interrupt == Some(InterruptAt::AfterWorktree) {
                    return Err(self.interrupted(record, InterruptAt::AfterWorktree)?);
                }
                self.apply_commits(record)
            }
            Phase::WorktreeReady => self.apply_commits(record),
        }
    }

    fn ensure_worktree(&self, record: &Record) -> Result<()> {
        if record.worktree.exists() {
            let listed = self.git.worktrees(&self.repo)?;
            if listed.iter().any(|entry| same_path(&entry.path, &record.worktree)) {
                return Ok(());
            }
            return Err(Error::OccupiedPath {
                path: record.worktree.clone(),
            });
        }
        if let Some(parent) = record.worktree.parent() {
            fs::create_dir_all(parent)?;
        }
        self.git
            .add_detached_worktree(&self.repo, &record.worktree, &record.expected_target)
    }

    fn apply_commits(&self, record: &mut Record) -> Result<Candidate> {
        let status = self.git.status(&record.worktree)?;
        if status.iter().any(crate::git::StatusEntry::conflicted) {
            record.phase = Phase::Conflict;
            record.conflicted_paths = status
                .into_iter()
                .filter(|entry| entry.conflicted())
                .map(|entry| entry.path)
                .collect();
            self.save(record)?;
            return self.view(record);
        }
        let head = self.git.resolve_commit(&record.worktree, "HEAD")?;
        if record.candidate.as_deref() == Some(head.as_str()) && record.next_commit >= record.source_commits.len() {
            return self.finish_candidate(record);
        }
        let expected_head = record.last_head.as_deref().unwrap_or(&record.expected_target);
        if head.as_str() != expected_head {
            return Err(Error::Inconsistent {
                operation: OperationId::from_stored(&record.operation_id)?,
                detail: format!("integration worktree HEAD is `{head}`, expected `{expected_head}` before cherry-pick"),
            });
        }
        while record.next_commit < record.source_commits.len() {
            let commit = record.source_commits[record.next_commit].clone();
            let out = self.git.cherry_pick(&record.worktree, &commit)?;
            if out.status.success() {
                record.next_commit += 1;
                record.last_head = Some(self.git.resolve_commit(&record.worktree, "HEAD")?.to_string());
                self.save(record)?;
                continue;
            }
            let status = self.git.status(&record.worktree)?;
            let conflicts: Vec<String> = status
                .iter()
                .filter(|entry| entry.conflicted())
                .map(|entry| entry.path.clone())
                .collect();
            if conflicts.is_empty() {
                return Err(Error::Git {
                    args: format!("cherry-pick --no-edit {commit}"),
                    message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
                });
            }
            record.phase = Phase::Conflict;
            record.conflicted_paths = conflicts;
            self.save(record)?;
            return self.view(record);
        }
        let head = self.git.resolve_commit(&record.worktree, "HEAD")?;
        record.candidate = Some(head.to_string());
        self.save(record)?;
        self.finish_candidate(record)
    }

    fn finish_candidate(&self, record: &mut Record) -> Result<Candidate> {
        let Some(candidate) = record.candidate.clone() else {
            return Err(Error::Inconsistent {
                operation: OperationId::from_stored(&record.operation_id)?,
                detail: "clean candidate is missing its commit".to_owned(),
            });
        };
        if !self.git.is_ancestor(&self.repo, &record.expected_target, &candidate)? {
            return Err(Error::NotFastForward {
                target: record.expected_target.clone(),
                candidate: candidate.clone(),
            });
        }
        if self.git.ref_exists(&self.repo, &record.integrate_ref)? {
            let current = self.git.resolve_commit(&self.repo, &record.integrate_ref)?;
            if current.as_str() != candidate {
                return Err(Error::OccupiedRef {
                    reference: record.integrate_ref.clone(),
                });
            }
        } else {
            self.git.create_ref(&self.repo, &record.integrate_ref, &candidate)?;
        }
        if record.checks.is_empty() && !record.planned_checks.is_empty() {
            record.checks = self.run_checks(&record.worktree, &record.planned_checks)?;
        }
        record.phase = Phase::Prepared;
        record.conflicted_paths.clear();
        self.save(record)?;
        self.view(record)
    }

    fn run_checks(&self, worktree: &Path, checks: &[Vec<String>]) -> Result<Vec<CheckResult>> {
        let mut results = Vec::new();
        for args in checks {
            let out = self.git.read_only(worktree, args)?;
            results.push(CheckResult {
                args: args.clone(),
                exit_code: out.status.code(),
                passed: out.status.success(),
                stdout_excerpt: excerpt(&out.stdout),
                stderr_excerpt: excerpt(&out.stderr),
            });
        }
        Ok(results)
    }

    fn view(&self, record: &Record) -> Result<Candidate> {
        let operation_id = OperationId::from_stored(&record.operation_id)?;
        let candidate = record.candidate.as_deref().map(parse_oid).transpose()?;
        let diff = if let Some(oid) = &candidate
            && !matches!(record.phase, Phase::Conflict | Phase::Abandoned)
        {
            let request = ReviewRequest::new(&self.repo, &record.expected_target, oid.as_str())
                .with_limits(record.limits.clone());
            Some(review_commits(&request)?)
        } else {
            None
        };
        let approval = if record.approved {
            Some(Approval {
                operation_id: operation_id.clone(),
                candidate: candidate.clone().ok_or_else(|| Error::Inconsistent {
                    operation: operation_id.clone(),
                    detail: "approval is missing a candidate".to_owned(),
                })?,
                target_ref: record.target_ref.clone(),
                expected_target: parse_oid(&record.expected_target)?,
                source_commits: record
                    .source_commits
                    .iter()
                    .map(|oid| parse_oid(oid))
                    .collect::<Result<Vec<_>>>()?,
                task_base: parse_oid(&record.task_base)?,
                task_head: parse_oid(&record.task_head)?,
            })
        } else {
            None
        };
        Ok(Candidate {
            operation_id,
            task_id: record.task_id.clone(),
            phase: record.phase,
            target_ref: record.target_ref.clone(),
            expected_target: parse_oid(&record.expected_target)?,
            task_base: parse_oid(&record.task_base)?,
            task_head: parse_oid(&record.task_head)?,
            source_commits: record
                .source_commits
                .iter()
                .map(|oid| parse_oid(oid))
                .collect::<Result<Vec<_>>>()?,
            candidate,
            worktree: record.worktree.clone(),
            integrate_ref: record.integrate_ref.clone(),
            conflicted_paths: record.conflicted_paths.clone(),
            checks: record.checks.clone(),
            checks_passed: checks_passed(&record.checks),
            diff,
            approval,
        })
    }

    fn bind(&self, approval: &Approval, record: &Record) -> Result<()> {
        let operation = OperationId::from_stored(&record.operation_id)?;
        if approval.operation_id != operation {
            return Err(Error::ApprovalMismatch("operation id differs".to_owned()));
        }
        let Some(candidate) = record.candidate.as_deref() else {
            return Err(Error::ApprovalMismatch("candidate is not ready".to_owned()));
        };
        if approval.candidate.as_str() != candidate {
            return Err(Error::ApprovalMismatch("candidate sha differs".to_owned()));
        }
        let target = self.git.canonical_branch(&self.repo, &approval.target_ref)?;
        if target != record.target_ref {
            return Err(Error::ApprovalMismatch("target ref differs".to_owned()));
        }
        if approval.expected_target.as_str() != record.expected_target {
            return Err(Error::ApprovalMismatch("expected target sha differs".to_owned()));
        }
        if approval.task_base.as_str() != record.task_base || approval.task_head.as_str() != record.task_head {
            return Err(Error::ApprovalMismatch("task base or head differs".to_owned()));
        }
        let approved: Vec<String> = approval
            .source_commits
            .iter()
            .map(|oid| oid.as_str().to_owned())
            .collect();
        if approved != record.source_commits {
            return Err(Error::ApprovalMismatch("source commits differ".to_owned()));
        }
        Ok(())
    }

    fn ensure_live(&self, record: &mut Record) -> Result<()> {
        let target = self.git.resolve_commit(&self.repo, &record.target_ref)?;
        if target.as_str() != record.expected_target {
            let expected = record.expected_target.clone();
            let actual = target.to_string();
            self.drop_approval(record)?;
            return Err(Error::TargetMoved { expected, actual });
        }
        let branch_to_check = record
            .task_branch
            .clone()
            .unwrap_or_else(|| task_branch(&record.task_id));
        if self.git.ref_exists(&self.repo, &branch_to_check)? {
            let actual = self.git.resolve_commit(&self.repo, &branch_to_check)?;
            if actual.as_str() != record.task_head {
                let expected = record.task_head.clone();
                let actual = actual.to_string();
                self.drop_approval(record)?;
                return Err(Error::SourceMoved { expected, actual });
            }
        } else if record.task_branch.is_some() {
            let expected = record.task_head.clone();
            self.drop_approval(record)?;
            return Err(Error::SourceMoved {
                expected,
                actual: "deleted".to_owned(),
            });
        }
        if let Some(candidate) = record.candidate.clone() {
            if !self.git.ref_exists(&self.repo, &record.integrate_ref)? {
                self.drop_approval(record)?;
                return Err(Error::ApprovalMismatch(format!(
                    "integrate ref `{}` is missing",
                    record.integrate_ref
                )));
            }
            let actual = self.git.resolve_commit(&self.repo, &record.integrate_ref)?;
            if actual.as_str() != candidate {
                self.drop_approval(record)?;
                return Err(Error::ApprovalMismatch(format!(
                    "integrate ref `{actual}` does not match candidate `{candidate}`"
                )));
            }
        }
        Ok(())
    }

    fn drop_approval(&self, record: &mut Record) -> Result<()> {
        record.approved = false;
        record.method = None;
        if matches!(record.phase, Phase::Approved | Phase::Promoting) {
            record.phase = Phase::Prepared;
        }
        self.save(record)
    }

    fn invalidate(&self, record: &mut Record, expected: &str, actual: &str) -> Result<Promotion> {
        record.approved = false;
        record.method = None;
        record.phase = Phase::Prepared;
        self.save(record)?;
        Err(Error::TargetMoved {
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        })
    }

    fn mutation_failed(&self, record: &mut Record, candidate: &CommitOid, error: Error) -> Result<Promotion> {
        let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
        if actual == *candidate {
            record.ref_updated = true;
            self.save(record)?;
            return self.finish_recorded(record, candidate);
        }
        if actual.as_str() != record.expected_target {
            record.approved = false;
            record.method = None;
            record.phase = Phase::Prepared;
            self.save(record)?;
            return Err(Error::TargetMoved {
                expected: record.expected_target.clone(),
                actual: actual.to_string(),
            });
        }
        record.phase = Phase::Approved;
        record.method = None;
        self.save(record)?;
        Err(error)
    }

    fn already_promoted(&self, record: &Record, candidate: &CommitOid) -> Result<Promotion> {
        let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
        if actual == *candidate {
            self.promotion_from(record, candidate)
        } else {
            Err(Error::TargetMoved {
                expected: candidate.to_string(),
                actual: actual.to_string(),
            })
        }
    }

    fn finish_recorded(&self, record: &mut Record, candidate: &CommitOid) -> Result<Promotion> {
        let actual = self.git.resolve_commit(&self.repo, &record.target_ref)?;
        if actual != *candidate {
            return Err(Error::TargetMoved {
                expected: candidate.to_string(),
                actual: actual.to_string(),
            });
        }
        record.phase = Phase::Promoted;
        record.ref_updated = true;
        self.save(record)?;
        self.promotion_from(record, candidate)
    }

    fn promotion_from(&self, record: &Record, candidate: &CommitOid) -> Result<Promotion> {
        let Some(method) = record.method.clone() else {
            return Err(Error::Inconsistent {
                operation: OperationId::from_stored(&record.operation_id)?,
                detail: "promoted operation has no recorded method".to_owned(),
            });
        };
        Ok(Promotion {
            operation_id: OperationId::from_stored(&record.operation_id)?,
            target_ref: record.target_ref.clone(),
            previous: parse_oid(&record.expected_target)?,
            promoted: candidate.clone(),
            method,
        })
    }

    fn checkout_clean(&self, record: &Record, candidate: &CommitOid) -> Result<Option<bool>> {
        let Some(PromoteMethod::FastForward { checkout }) = &record.method else {
            return Ok(None);
        };
        if !checkout.exists() {
            return Ok(None);
        }
        let head = self.git.resolve_commit(checkout, "HEAD")?;
        if head != *candidate {
            return Ok(Some(false));
        }
        Ok(Some(self.git.status(checkout)?.is_empty()))
    }

    fn interrupted(&self, record: &Record, at: InterruptAt) -> Result<Error> {
        Ok(Error::Interrupted {
            operation: OperationId::from_stored(&record.operation_id)?,
            at,
        })
    }

    fn candidate_oid(&self, record: &Record) -> Result<CommitOid> {
        let Some(oid) = record.candidate.as_deref() else {
            return Err(Error::ApprovalMismatch("candidate is not ready".to_owned()));
        };
        parse_oid(oid)
    }

    fn same_inputs(&self, record: &Record, reserved: &Reservation) -> Result<()> {
        if record.task_id != reserved.task_id
            || record.task_base != reserved.task_base
            || record.task_head != reserved.task_head
            || record.target_ref != reserved.target_ref
            || record.expected_target != reserved.expected_target
            || record.source_commits != reserved.source_commits
        {
            return Err(Error::DuplicateRequest {
                request_id: record.request_id.clone().unwrap_or_default(),
                reason: "journaled inputs differ from the reservation".to_owned(),
            });
        }
        Ok(())
    }

    fn save(&self, record: &Record) -> Result<()> {
        journal::write_json(&self.op_path(&record.operation_id), record)
    }

    fn load_id(&self, operation: &OperationId) -> Result<Record> {
        let path = self.op_path(operation.as_str());
        if !path.is_file() {
            return Err(Error::UnknownOperation(operation.to_string()));
        }
        journal::read_json(&path)
    }

    fn root(&self) -> PathBuf {
        self.common.join("mc-integrate")
    }

    fn op_path(&self, id: &str) -> PathBuf {
        self.root().join("operations").join(format!("{id}.json"))
    }

    fn request_path(&self, id: &str) -> PathBuf {
        self.root().join("requests").join(format!("{id}.json"))
    }

    fn op_lock(&self, id: &str) -> PathBuf {
        self.root().join("locks").join(format!("op-{id}.lock"))
    }

    fn target_lock(&self, reference: &str) -> PathBuf {
        let safe: String = reference
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
            .collect();
        self.root().join("locks").join(format!("target-{safe}.lock"))
    }
}

struct Spec {
    request_id: Option<String>,
    task_id: String,
    task_branch: Option<String>,
    task_base: String,
    task_head: String,
    target_ref: String,
    expected_target: String,
    source_commits: Vec<String>,
    worktree_path: Option<PathBuf>,
    checks: Vec<crate::types::GitCheck>,
    limits: mc_review::ReviewLimits,
}

fn task_branch(task_id: &str) -> String {
    format!("refs/heads/mc/task/{task_id}")
}

fn integrate_ref(operation_id: &str) -> String {
    format!("refs/heads/mc/integrate/{operation_id}")
}

fn default_worktree(operation_id: &OperationId) -> PathBuf {
    std::env::temp_dir().join("mc-integrate").join(operation_id.as_str())
}

fn checks_passed(checks: &[CheckResult]) -> bool {
    checks.iter().all(|check| check.passed)
}

fn excerpt(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= EXCERPT {
        text.trim().to_owned()
    } else {
        let mut end = EXCERPT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", text[..end].trim_end())
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    norm(&left) == norm(&right)
}

fn norm(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/').to_owned();
    if cfg!(windows) { text.to_ascii_lowercase() } else { text }
}
