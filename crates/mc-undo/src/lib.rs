//! Conflict-aware workspace undo for edit and write tool snapshots.
//!
//! Shell (`run`) side effects are excluded. Every undo batch preflights all affected workspace
//! paths before mutating any file on disk, preserves raw bytes verbatim, and compensates partial
//! failures back to the pre-undo on-disk state.

mod contract;
mod engine;
mod error;

pub use contract::{ChangeKind, FileSnapshot, UndoChange};
pub use engine::{
    UndoPlan, UndoReport, UndoneAction, UndoneChange, preflight, undo_call, undo_call_with_store, undo_changes,
    undo_changes_with_store,
};
pub use error::{
    CompensationFailure, ConflictReason, InvalidChangeError, InvalidChangeReason, UndoConflict, UndoError,
};
