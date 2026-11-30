//! The react loop: a domain-free driver over an
//! [`Engine`](agentic_core::react::Engine) and a
//! [`Toolset`](agentic_core::react::Toolset).

mod archive;
mod ask_user;
mod budget;
mod budget_final;
mod dispatch;
mod driver;
mod events;
mod memory;
mod nudge;
mod results;
mod resume;
mod resume_guard;
mod store;
mod store_db;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;

pub use archive::{
    ArchiveError, ArchiveKey, ArchivedResult, ColumnKind, MAX_PAGE_ROWS, NoArchive, PageRequest,
    RESULT_TTL, ResultArchive, ResultPage, column_kinds, page,
};
pub use ask_user::AskUser;
pub use budget::BudgetMeter;
pub use budget_final::{BUDGET_FINAL_PROMPT, BUDGET_FINAL_STATE};
pub use dispatch::DispatchCx as LoopCx;
pub use driver::{Budgets, LoopConfig, LoopOutcome, run_loop};
pub use events::ReactEvent;
pub use memory::{
    DbMemoryStore, FileMemoryStore, MAX_NOTE_CHARS, MEMORY_TOOLS, MemoryError, MemoryGate,
    MemoryStore, MergeError, MergePlan, MergeReport, Note, NoteFact, NoteOp, NoteOwner,
    REFLECT_PROMPT, REFLECT_STATE, Reflect, RunMemory, fits, latest, memory_tools, merge_notes,
    notes_listed, notes_section, plan_merge,
};
pub use nudge::Nudge;
pub use results::{DEFAULT_PREVIEW_ROWS, MEMORY_ROWS, Preview, ResultStore, StoredResult};
pub use resume::{ResumeInput, SuspensionInput, resume_loop, suspension_data};
pub use resume_guard::already_terminal;
pub use store::{InMemoryStore, Rebuilt, StoreError, TranscriptStore, rebuild};
pub use store_db::DbTranscriptStore;
