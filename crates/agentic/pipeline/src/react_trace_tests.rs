//! A react run's notes reach the model and not its spans: `with_memory` puts
//! the notes section in the system prompt and tells the run's
//! `TraceRedaction` to record a marker in its place, and to record no memory
//! tool arguments. The span side of the redaction is
//! `agentic_llm::genai`'s `a_redacted_round_records_no_private_text`.

use std::sync::Arc;

use agentic_llm::genai::OMITTED_ARGUMENTS;
use agentic_runtime::react::{FileMemoryStore, MemoryStore, Note, RunMemory, notes_section};
use serde_json::json;

use crate::react_run::tests::react_run;

const SECRET: &str = "the CFO's bonus target is 12%";

fn memory(writes: bool) -> RunMemory {
    let note = Note {
        note_id: "n1".into(),
        text: SECRET.into(),
        recorded_at: chrono::Utc::now(),
    };
    let store = FileMemoryStore::new(std::env::temp_dir().join("react-trace-notes.jsonl"));
    RunMemory {
        notes: vec![note],
        writes: writes.then(|| Arc::new(store) as Arc<dyn MemoryStore>),
        quiet: true,
    }
}

#[test]
fn the_model_gets_the_notes_and_the_span_a_marker() {
    let dir = tempfile::tempdir().unwrap();
    let run = react_run(Vec::new(), dir.path()).with_memory(memory(false));
    assert!(run.system.contains(SECRET), "the model is still told");
    let recorded = run.trace.system(&run.system);
    assert!(!recorded.contains(SECRET), "{recorded}");
    assert!(recorded.contains("[memory notes omitted: 1]"), "{recorded}");
    // Only the section is replaced: the rest is recorded as it was.
    let section = notes_section(&memory(false).notes).unwrap();
    assert_eq!(
        recorded,
        run.system.replace(&section, "[memory notes omitted: 1]")
    );
}

#[test]
fn a_run_that_writes_notes_records_no_remember_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let run = react_run(Vec::new(), dir.path()).with_memory(memory(true));
    let history = vec![json!({"role": "assistant", "content": [
        {"type": "tool_use", "id": "a", "name": "remember", "input": {"text": SECRET}},
        {"type": "tool_use", "id": "b", "name": "query", "input": {"sql": "select 1"}}
    ]})];
    let recorded = serde_json::to_string(&run.trace.messages(&history)).unwrap();
    assert!(!recorded.contains(SECRET), "{recorded}");
    assert!(recorded.contains(OMITTED_ARGUMENTS), "{recorded}");
    assert!(recorded.contains("select 1"), "{recorded}");
}

#[test]
fn a_run_without_notes_records_its_prompt_whole() {
    let dir = tempfile::tempdir().unwrap();
    let run = react_run(Vec::new(), dir.path());
    assert_eq!(run.trace.system(&run.system), run.system);
}
