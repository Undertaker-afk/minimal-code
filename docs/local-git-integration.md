# Local Git Integration (`mc-git`)

Typed local Git integration for [PLAN.md §21.3.2](../PLAN.md#2132-local-git-branches-and-integration).

`mc-git` inspects a completed task's immutable `base` and `head` commits, prepares a candidate in a separate detached integration worktree, requires explicit approval bound to that candidate and the expected target tip, and promotes the target branch locally without pushing or discarding work.

## Core API (`crates/mc-git`)

Entry point: [`GitService`](../crates/mc-git/src/service.rs) (re-exported at the crate root in [`lib.rs`](../crates/mc-git/src/lib.rs)).

| Method | Purpose |
|---|---|
| `GitService::open(repo)` | Opens a non-bare local repository and initializes `<git-common-dir>/mc-integrate` so linked worktrees share one journal. |
| `inspect_task(&CompletedTask)` | Resolves immutable `base` and `head`, runs `mc_review::review_commits`, lists linear/merge commits in `base..head` oldest-first, and checks `refs/heads/mc/task/<task_id>` if present. |
| `prepare(PrepareRequest)` | Validates local `target_ref` (`refs/heads/*`), ordered non-merge `source_commits` within `base..head`, and read-only `GitCheck` commands; reserves `request_id` idempotently; creates a detached worktree at `expected_target`; cherry-picks commits in order; creates `refs/heads/mc/integrate/<op_id>` and runs checks; returns `Candidate` (`Phase::Prepared` or `Phase::Conflict`). |
| `resolve(&OperationId)` | Resumes a `Phase::Conflict` operation after conflicts are resolved in the integration worktree (via staged `CHERRY_PICK_HEAD` or an already-committed resolution), applies any remaining `source_commits`, and transitions to `Phase::Prepared`. |
| `approve(&Approval)` | Verifies that every bound field (`operation_id`, `candidate`, `target_ref`, `expected_target`, `source_commits`, `task_base`, `task_head`), check status, live target tip, `integrate_ref`, and `mc/task/<task_id>` still match, then records `Phase::Approved`. |
| `promote(&Approval)` | Acquires a per-target lock, re-verifies live refs and fast-forward ancestry, journals `Phase::Promoting`, and updates `target_ref` (fast-forward via `merge --ff-only` when checked out and clean; compare-and-swap via `update-ref` when not checked out). Idempotent on `Phase::Promoted`. |
| `recover(&OperationId)` | Reconciles the journal against live refs and worktrees without cherry-picking or modifying target refs; finishes `Phase::Promoting` if the target already points to `candidate`, reverts `Phase::Promoting` to `Phase::Approved` if the target never moved, or reports `Recovery::TargetMoved` / `Conflict` / `Pending` / `Idle`. |
| `abort(&OperationId)` | Removes a clean, unpromoted integration worktree and `refs/heads/mc/integrate/<op_id>`, transitioning to `Phase::Abandoned`. Refuses dirty/conflicted worktrees (`Error::UnresolvedWorktree`) and promoted/promoting operations. |
| `force_abort(&OperationId)` | Explicitly abandons an unpromoted candidate even when its integration worktree is conflicted or dirty, while still refusing promoted/promoting operations and never touching `target_ref` or the task branch. |
| `cleanup(&OperationId)` | Removes a clean integration worktree and `integrate_ref` after `Phase::Promoted` (or `Phase::Abandoned`) without changing `Phase::Promoted`. |
| `operation(&OperationId)` / `list_operations()` | Reads a journaled `Candidate` (refreshing its `DiffReview` from Git objects) or lists all journaled `OperationId`s. |

`Candidate::to_approval(&self)` constructs an [`Approval`](../crates/mc-git/src/types.rs) bound to the prepared candidate's exact OIDs and target ref.

## Runtime Wiring (`crates/mc-runtime`)

[`Session`](../crates/mc-runtime/src/session.rs) exposes convenience wrappers over the session's workspace root and [`crates/mc-runtime/src/lib.rs`](../crates/mc-runtime/src/lib.rs) re-exports the `mc-git` types (`GitService`, `GitCompletedTask`, `GitPrepareRequest`, `GitCandidate`, `GitApproval`, `GitPromotion`, `GitRecovery`, `GitAbortReport`, etc.):

- `Session::git_service()`
- `Session::inspect_git_task(&task)`
- `Session::prepare_git_candidate(request)`
- `Session::resolve_git_conflict(&op_id)`
- `Session::approve_git_candidate(&approval)`
- `Session::promote_git_candidate(&approval)` (refuses while a prompt run is in flight or the session is closed)
- `Session::recover_git_operation(&op_id)`
- `Session::abort_git_operation(&op_id)`

## Safety Guarantees

1. **Local-only, sanitized Git invocations**: All `git` calls use argument arrays with ambient `GIT_*` environment variables stripped, `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL` pointed at the null device, `core.hooksPath` pointed at an empty directory, `diff.external=`, `core.fsmonitor=`, and `filter.lfs.*` disabled. No `push`, `fetch`, or `reset --hard` is ever executed.
2. **Immutable inspection & selection**: `inspect_task` diffs immutable `base` and `head` commits via `mc-review`, ignoring dirty working-tree files in the parent checkout. `prepare` rejects remote-tracking target refs, out-of-range commits, duplicate commits, merge commits, and non-read-only or unsafe check flags (`Error::CheckRejected`).
3. **Explicit bound approval**: Approval binds `operation_id`, `candidate`, `target_ref`, `expected_target`, `source_commits`, `task_base`, and `task_head`. Target movement (`Error::TargetMoved`) or `mc/task/<task_id>` movement (`Error::SourceMoved`) invalidates approval while preserving the candidate and integration worktree.
4. **Dirty checkout & concurrent promotion protection**: Checked-out targets (including sibling worktrees) require a completely clean index and working tree (no staged, modified, or untracked files); otherwise `promote` refuses with `Error::DirtyCheckout`. Concurrent promotions serialize on a per-target file lock and compare-and-swap / verify the target tip, so the loser receives `Error::TargetMoved` without losing its candidate.
5. **Conflict & crash recovery without data loss**: Conflicts retain the integration worktree on disk (`Phase::Conflict`) and strict `abort` refuses to delete unresolved worktrees (`Error::UnresolvedWorktree`). Durable JSON journals under `<git-common-dir>/mc-integrate/` record intent before mutating refs, and `recover` reconciles live refs without ever re-applying commits.
