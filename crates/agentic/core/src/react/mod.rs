//! A react (reason + act) loop, domain-free: the tool and engine traits, the
//! transcript the loop feeds the engine, and the loop itself (dispatch, budgets,
//! nudges, resume, memory across runs, the run's result store). Engines live in
//! `agentic-llm`. The stores that do I/O (`DbMemoryStore`, `FileMemoryStore`,
//! `DbTranscriptStore`) stay in `agentic-runtime`, which re-exports everything
//! here at its old path `agentic_runtime::react` (domain R7: the domains name
//! this module, not the runtime).

pub mod engine;
pub mod tool;
pub mod transcript;

mod archive;
mod ask_user;
mod budget;
mod budget_final;
mod dispatch;
mod driver;
mod events;
mod memory;
mod must_finish;
mod nudge;
mod results;
mod resume;
mod resume_guard;
mod store;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;

pub use engine::{
    Decision, DoneHook, Engine, EngineError, EventSink, ToolCallReq, Turn, TurnUsage,
};
pub use tool::{Artifact, Effect, ResultHandle, Tool, ToolCx, ToolFailure, ToolReply, Toolset};
pub use transcript::{Entry, PriorTurn, Transcript};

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
    MAX_NOTE_CHARS, MEMORY_TOOLS, MemoryError, MemoryGate, MemoryStore, MergeError, MergePlan,
    MergeReport, Note, NoteFact, NoteOp, REFLECT_PROMPT, REFLECT_STATE, Reflect, RunMemory, fits,
    latest, memory_tools, merge_notes, notes_listed, notes_section, plan_merge,
};
pub use must_finish::MustFinish;
pub use nudge::Nudge;
pub use results::{DEFAULT_PREVIEW_ROWS, MEMORY_ROWS, Preview, ResultStore, StoredResult};
pub use resume::{ResumeInput, SuspensionInput, resume_loop, suspension_data};
pub use resume_guard::already_terminal;
pub use store::{InMemoryStore, Rebuilt, StoreError, TranscriptStore, rebuild};
