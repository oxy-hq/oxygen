use super::*;

#[test]
fn triage_prompt_includes_question() {
    let intent = make_intent();
    let prompt = build_triage_user_prompt(&intent, &[], "");
    assert!(
        prompt.contains("total revenue"),
        "should contain the raw question"
    );
    assert!(
        prompt.contains("search_automations"),
        "should instruct to call search_automations"
    );
    assert!(
        prompt.contains("search_catalog"),
        "should instruct to use search_catalog for discovery"
    );
}

#[test]
fn triage_prompt_instructs_missing_members() {
    let intent = make_intent();
    let prompt = build_triage_user_prompt(&intent, &[], "");
    assert!(
        prompt.contains("missing_members"),
        "should instruct about missing_members"
    );
}

#[test]
fn triage_prompt_instructs_propose_semantic_query() {
    let intent = make_intent();
    let prompt = build_triage_user_prompt(&intent, &[], "");
    assert!(
        prompt.contains("propose_semantic_query"),
        "should instruct to call propose_semantic_query tool"
    );
}

#[test]
fn triage_tools_include_propose_semantic_query() {
    let tools = crate::tools::triage_tools(false);
    assert!(
        tools.iter().any(|t| t.name == "propose_semantic_query"),
        "triage_tools must include propose_semantic_query"
    );
}

#[test]
fn triage_response_schema_does_not_contain_semantic_query() {
    let schema = crate::schemas::triage_response_schema();
    let props = schema.schema["properties"].as_object().unwrap();
    assert!(
        !props.contains_key("semantic_query"),
        "semantic_query should be a tool, not in the response schema"
    );
    assert!(
        !props.contains_key("semantic_confidence"),
        "semantic_confidence moved to propose_semantic_query tool"
    );
}

// ── Interpretation prompt ────────────────────────────────────────────────

#[test]
fn interpret_prompt_includes_last_turn_for_comparison() {
    let prior = vec![
        make_completed_turn("First question", "First answer"),
        make_completed_turn("What is revenue by region?", "West leads."),
    ];
    let result = make_result();
    let prompt = build_interpret_user_prompt(
        "How about by product category?",
        &[],
        &result,
        None,
        &prior,
        None,
    );
    assert!(
        prompt.contains("Previous question:"),
        "should include prior question label"
    );
    assert!(
        prompt.contains("What is revenue by region?"),
        "should include last prior question"
    );
    assert!(
        prompt.contains("West leads."),
        "should include last prior answer"
    );
    assert!(
        prompt.contains("comparatively"),
        "should mention comparative framing"
    );
}

#[test]
fn interpret_prompt_without_session_history_has_no_prior_question() {
    let result = make_result();
    let prompt = build_interpret_user_prompt("What is revenue?", &[], &result, None, &[], None);
    assert!(
        !prompt.contains("Previous question:"),
        "no prior question section when no prior turns",
    );
}

#[test]
fn session_turns_section_formats_multiple_turns() {
    let turns = vec![
        make_completed_turn("Q1", "A1"),
        make_completed_turn("Q2", "A2"),
    ];
    let section = format_session_turns_section(&turns);
    assert!(section.contains("Turn 1:"));
    assert!(section.contains("Turn 2:"));
    assert!(section.contains("Q1"));
    assert!(section.contains("A2"));
}

#[test]
fn session_turns_section_empty_for_no_turns() {
    assert_eq!(format_session_turns_section(&[]), "");
}

// ── strip_json_fences ─────────────────────────────────────────────────────

#[test]
fn strip_fences_removes_json_code_fence() {
    let raw = "```json\n{\"key\": \"value\"}\n```";
    assert_eq!(strip_json_fences(raw), "{\"key\": \"value\"}");
}

#[test]
fn strip_fences_removes_plain_code_fence() {
    let raw = "```\n{\"key\": \"value\"}\n```";
    assert_eq!(strip_json_fences(raw), "{\"key\": \"value\"}");
}

#[test]
fn strip_fences_bare_json_is_unchanged() {
    let raw = "{\"question_type\": \"Trend\"}";
    assert_eq!(strip_json_fences(raw), raw);
}

#[test]
fn strip_fences_trims_surrounding_whitespace() {
    let raw = "  \n  {\"a\": 1}  \n  ";
    assert_eq!(strip_json_fences(raw), "{\"a\": 1}");
}

#[test]
fn strip_fences_json_fence_with_extra_whitespace() {
    let raw = "  ```json\n  SELECT 1\n  ```  ";
    assert_eq!(strip_json_fences(raw), "SELECT 1");
}

#[test]
fn strip_fences_empty_string() {
    assert_eq!(strip_json_fences(""), "");
}

#[test]
fn strip_fences_partial_fence_not_stripped() {
    let raw = "```json\n{\"a\":1}";
    let result = strip_json_fences(raw);
    assert!(
        result.contains("{\"a\":1}"),
        "JSON content must be preserved: '{result}'"
    );
}
