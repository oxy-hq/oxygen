//! The react loop, re-exported from `agentic_core::react` at its old path
//! (domain R7), plus the two stores over Oxy's Postgres, which stay here
//! beside the database: [`DbMemoryStore`] (`agent_memory_notes`) and
//! [`DbTranscriptStore`] (`agentic_run_events`), and the eval's file-backed
//! [`FileMemoryStore`]: the stores do I/O, the loop in core does not.

mod memory_db;
mod memory_file;
mod store_db;

pub use agentic_core::react::{
    ArchiveError, ArchiveKey, ArchivedResult, AskUser, BUDGET_FINAL_PROMPT, BUDGET_FINAL_STATE,
    BudgetMeter, Budgets, ColumnKind, DEFAULT_PREVIEW_ROWS, InMemoryStore, LoopConfig, LoopCx,
    LoopOutcome, MAX_NOTE_CHARS, MAX_PAGE_ROWS, MEMORY_ROWS, MEMORY_TOOLS, MemoryError, MemoryGate,
    MemoryStore, MergeError, MergePlan, MergeReport, NoArchive, Note, NoteFact, NoteOp, Nudge,
    PageRequest, Preview, REFLECT_PROMPT, REFLECT_STATE, RESULT_TTL, ReactEvent, Rebuilt, Reflect,
    ResultArchive, ResultPage, ResultStore, ResumeInput, RunMemory, StoreError, StoredResult,
    SuspensionInput, TranscriptStore, already_terminal, column_kinds, fits, latest, memory_tools,
    merge_notes, notes_listed, notes_section, page, plan_merge, rebuild, resume_loop, run_loop,
    suspension_data,
};
pub use memory_db::{DbMemoryStore, NoteOwner};
pub use memory_file::FileMemoryStore;
pub use store_db::DbTranscriptStore;
