//! The system prompt for a react analytics run.
//!
//! No date line: the engine's `system_date_hint` carries today's date, so a
//! line here would say it twice.

use std::fmt::Write;

use super::files::FileKind;
use super::verified::VerifiedQuery;

/// Paths listed before the prompt says "use search" for the rest.
const MAX_FILES_LISTED: usize = 200;
/// Verified queries listed before the prompt says "use search" for the rest.
const MAX_VERIFIED_LISTED: usize = 100;

const CITATION_RULE: &str = "Cite each result you use as {{result:<id>}}. \
    Mark the one result that answers the question as {{result:<id>|primary}}.";

const LOOK_RULE: &str = "- Look before you query: use search and read to find the views, \
    topics and SQL that cover the question.";

/// Only when the agent has verified queries. Before the source rule: a
/// verified query that answers the question outranks the semantic model.
const VERIFIED_RULE: &str = "- Check the verified queries first. When one answers the question, \
    run it with `query` and `verified` set to its id: it runs as written. Do not copy its SQL \
    into `sql` or edit it. Write your own query only when none answers the question.";

const SOURCE_RULE: &str = "- Prefer the semantic model when a view covers the question; write \
    raw SQL only for what it cannot express.";

/// For a `semantic_only` agent, whose `query` tool refuses raw `sql`.
const SEMANTIC_ONLY_RULE: &str = "- Query through the semantic model only: `query` refuses raw \
    `sql`. When the views cannot express the question, say so and answer what they can.";

const ANSWER_RULES: &str = "- Answer from query results only. Never state a number no result \
    returned.\n\
    - Compute final figures (averages, ratios, counts, rounding) in a query when it can \
    express them, not by hand in the answer.\n\
    - When the question limits what counts (only some months, records or rows), look at the \
    rows that limit applies to before answering.";

/// For a run a person can answer: when to call `ask_user`.
const ASK_RULES: &str = "- Ask the user only when the context cannot settle an ambiguity. To \
    ask, call `ask_user`. Never put the question in your answer instead: the run then ends, \
    and the user gets no prompt to reply to.\n\
    - When the question depends on who is asking (\"my region\", \"our store\", \"my \
    team\"), ask which one they mean: the data does not say who the user is. Do not \
    answer for all of them instead.";

/// For a run no person can answer (an auto-accept chat, an automation step, a
/// scheduled run), which has no `ask_user`: pick a reading and say which.
const NO_ASK_RULES: &str = "- No one can answer a question during this run, so do not ask \
    one. When the question can be read more than one way, answer the most likely reading, \
    and state in the answer which reading you chose.\n\
    - When the question depends on who is asking (\"my region\", \"our store\", \"my \
    team\"), the data does not say who the user is. Choose the most likely reading, and \
    state that assumption in the answer.";

const CHART_RULE: &str = "- Call `chart` only when the user asks for a chart, or when the \
    answer is a trend over time or a comparison across a few categories. Never chart a single \
    number.";

/// For an agent with an `llm.advisor`. Sonnet-class models cannot be forced
/// to call it, so the prompt says when. Only when stuck: on BIRD a call on
/// every question bought nothing, because Sonnet alone answered ~90% correctly
/// and the advisor then only added cost or a wrong turn.
const ADVISOR_RULE: &str = "- Call the advisor only when one of these is true:\n  \
    - A query returned no rows, an error, or a number that conflicts with another result.\n  \
    - You ran 3 queries and you still cannot answer.\n  \
    - The question has two readings and the views do not tell you which one is correct.\n\
    - Do not call the advisor for a direct lookup.";

/// Added by the loop to a `query` result after the third query, or at the
/// first failed one, when the agent has an advisor (`ReactAnalytics::nudge`).
pub(crate) const ADVISOR_NUDGE: &str = "[Note from the runtime: you ran 3 queries, or a query \
    failed. Unless these results already answer the question, call the advisor before your \
    next query.]";

/// For a run that returns SQL: what ends it, in place of the answer, ask and
/// chart rules.
const SUBMIT_RULES: &str = "- This run returns a query, not an answer. When you have the query \
    that answers the question, call `submit_sql` with it, and the run ends. Do not write an \
    answer in text.\n\
    - Another program runs the query you submit, so submit one complete read-only statement. \
    Do not put a row limit on it unless the question asks for one.\n\
    - No one can answer a question during this run. When the question can be read more than \
    one way, submit the query for the most likely reading.";

/// Such a run, when it can query too.
const CHECK_FIRST_RULE: &str = "- Use `query` to check names, values and joins before you \
    submit.";

const SUBMIT_SOURCE_RULE: &str = "- Prefer a `semantic` query when a view covers the question; \
    write raw `sql` only for what it cannot express.";

const SUBMIT_SEMANTIC_ONLY_RULE: &str = "- Write `semantic` queries only: raw `sql` is refused.";

const SUBMIT_VERIFIED_RULE: &str = "- Check the verified queries first. When one answers the \
    question, submit it with `verified` set to its id. Do not copy its SQL into `sql` or edit \
    it.";

/// The rules of a run that returns SQL.
fn submit_rules(p: &PromptInput<'_>) -> String {
    let source = match p.semantic_only {
        true => SUBMIT_SEMANTIC_ONLY_RULE,
        false => SUBMIT_SOURCE_RULE,
    };
    let optional = [
        (!p.verified.is_empty(), SUBMIT_VERIFIED_RULE),
        (true, source),
        (!p.databases.is_empty(), CHECK_FIRST_RULE),
        (true, SUBMIT_RULES),
        (p.advisor, ADVISOR_RULE),
    ];
    let mut rules = format!("How to work:\n{LOOK_RULE}");
    for (_, rule) in optional.iter().filter(|(on, _)| *on) {
        rules.push('\n');
        rules.push_str(rule);
    }
    rules
}

/// Which rules a run gets, from its [`PromptInput`].
#[derive(Clone, Copy)]
struct RuleSet {
    semantic_only: bool,
    advisor: bool,
    verified: bool,
    can_ask: bool,
}

fn tool_rules(r: RuleSet) -> String {
    let source = if r.semantic_only {
        SEMANTIC_ONLY_RULE
    } else {
        SOURCE_RULE
    };
    let verified = if r.verified {
        format!("{VERIFIED_RULE}\n")
    } else {
        String::new()
    };
    let ask = if r.can_ask { ASK_RULES } else { NO_ASK_RULES };
    let mut rules = format!(
        "How to work:\n{LOOK_RULE}\n{verified}{source}\n{ANSWER_RULES}\n{ask}\n{CHART_RULE}"
    );
    if r.advisor {
        rules.push('\n');
        rules.push_str(ADVISOR_RULE);
    }
    rules
}

pub struct PromptInput<'a> {
    pub instructions: &'a str,
    /// `(name, dialect)` per database.
    pub databases: &'a [(String, String)],
    pub files: &'a [(&'a str, FileKind)],
    /// The agent's `semantic_only`: the rules say raw `sql` is refused.
    pub semantic_only: bool,
    /// The agent has an advisor: the rules say when to call it.
    pub advisor: bool,
    /// The agent's verified queries: listed, with a rule to try them first.
    pub verified: &'a [VerifiedQuery],
    /// A person can answer `ask_user`. `false`: the rules say to pick the
    /// most likely reading and state it, and the run offers no `ask_user`
    /// (`ReactInputs::can_ask`).
    pub can_ask: bool,
    /// Set for a run that returns SQL: the databases, `(name, dialect)`, that
    /// it may submit a query for and cannot query.
    pub submit_only: Option<&'a [(String, String)]>,
}

fn kind_label(k: FileKind) -> &'static str {
    match k {
        FileKind::View => "view",
        FileKind::Topic => "topic",
        FileKind::Sql => "sql",
        FileKind::Doc => "doc",
    }
}

fn databases_section(databases: &[(String, String)]) -> String {
    let mut s = String::from("Databases (read-only):\n");
    for (name, dialect) in databases {
        let _ = writeln!(s, "- {name} ({dialect})");
    }
    s
}

/// The databases a run that returns SQL cannot query.
fn submit_only_section(databases: &[(String, String)]) -> String {
    let mut s = String::from(
        "Databases you cannot query (submit a `semantic` or `verified` query for them, never \
         raw `sql`):\n",
    );
    for (name, dialect) in databases {
        let _ = writeln!(s, "- {name} ({dialect})");
    }
    s
}

fn files_section(files: &[(&str, FileKind)]) -> String {
    let mut s = String::from("Workspace files:\n");
    for (path, kind) in files.iter().take(MAX_FILES_LISTED) {
        let _ = writeln!(s, "- {path} ({})", kind_label(*kind));
    }
    if files.len() > MAX_FILES_LISTED {
        let _ = writeln!(s, "… {} more, use search", files.len() - MAX_FILES_LISTED);
    }
    s
}

/// `- <id> (database <db>): <questions>`, the description standing in for
/// questions the header does not list.
fn verified_line(q: &VerifiedQuery) -> String {
    let mut line = format!("- {}", q.id);
    if let Some(db) = &q.database {
        let _ = write!(line, " (database {db})");
    }
    let about = if q.questions.is_empty() {
        q.description.clone().unwrap_or_default()
    } else {
        q.questions.join("; ")
    };
    if !about.is_empty() {
        let _ = write!(line, ": {about}");
    }
    line
}

/// The verified queries, one line each.
fn verified_section(queries: &[VerifiedQuery]) -> String {
    let mut s = String::from(
        "Verified queries (hand-written SQL for the questions listed; run one with `query` \
         and `verified` set to its id):\n",
    );
    for q in queries.iter().take(MAX_VERIFIED_LISTED) {
        let _ = writeln!(s, "{}", verified_line(q));
    }
    if queries.len() > MAX_VERIFIED_LISTED {
        let more = queries.len() - MAX_VERIFIED_LISTED;
        let _ = writeln!(s, "… {more} more, use search with kind sql");
    }
    s
}

pub fn system_prompt(p: PromptInput<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !p.instructions.trim().is_empty() {
        parts.push(p.instructions.trim().to_string());
    }
    if !p.databases.is_empty() || p.submit_only.is_none() {
        parts.push(databases_section(p.databases));
    }
    if let Some(dbs) = p.submit_only.filter(|dbs| !dbs.is_empty()) {
        parts.push(submit_only_section(dbs));
    }
    parts.push(files_section(p.files));
    let has_verified = !p.verified.is_empty();
    if has_verified {
        parts.push(verified_section(p.verified));
    }
    if p.submit_only.is_some() {
        parts.push(submit_rules(&p));
        return parts.join("\n\n");
    }
    parts.push(tool_rules(RuleSet {
        semantic_only: p.semantic_only,
        advisor: p.advisor,
        verified: has_verified,
        can_ask: p.can_ask,
    }));
    parts.push(CITATION_RULE.to_string());
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(files: &'a [(&'a str, FileKind)], dbs: &'a [(String, String)]) -> PromptInput<'a> {
        PromptInput {
            instructions: "Be brief.",
            databases: dbs,
            files,
            semantic_only: false,
            advisor: false,
            verified: &[],
            can_ask: true,
            submit_only: None,
        }
    }

    #[test]
    fn prompt_lists_databases_files_and_citation_rule() {
        let dbs = vec![("bird_financial".to_string(), "SQLite".to_string())];
        let files = [("financial/account.view.yml", FileKind::View)];
        let p = system_prompt(input(&files, &dbs));
        assert!(p.starts_with("Be brief."));
        assert!(p.contains("bird_financial"));
        assert!(p.contains("financial/account.view.yml"));
        assert!(p.contains(
            "Cite each result you use as {{result:<id>}}. \
             Mark the one result that answers the question as {{result:<id>|primary}}."
        ));
    }

    #[test]
    fn prompt_caps_the_file_list_at_200() {
        let names: Vec<String> = (0..250).map(|i| format!("f{i:03}.sql")).collect();
        let files: Vec<(&str, FileKind)> =
            names.iter().map(|n| (n.as_str(), FileKind::Sql)).collect();
        let p = system_prompt(input(&files, &[]));
        assert!(p.contains("f199.sql"));
        assert!(!p.contains("f200.sql"));
        assert!(p.contains("… 50 more, use search"));
    }

    #[test]
    fn semantic_only_prompt_says_sql_is_refused() {
        let plain = system_prompt(input(&[], &[]));
        assert!(plain.contains("write raw SQL only for what it cannot express"));
        assert!(!plain.contains("refuses raw `sql`"));
        let mut i = input(&[], &[]);
        i.semantic_only = true;
        let p = system_prompt(i);
        assert!(p.contains("`query` refuses raw `sql`"));
        assert!(!p.contains("write raw SQL"));
        assert!(p.contains("Never state a number no result returned."));
        assert!(p.contains("not by hand in the answer"), "{p}");
        assert!(p.contains("look at the rows that limit applies to"), "{p}");
    }

    #[test]
    fn a_question_about_the_askers_own_scope_is_asked_back() {
        let p = system_prompt(input(&[], &[]));
        assert!(p.contains("depends on who is asking"), "{p}");
        assert!(p.contains("Do not answer for all of them instead."), "{p}");
    }

    #[test]
    fn a_clarifying_question_is_an_ask_user_call_not_answer_text() {
        let p = system_prompt(input(&[], &[]));
        assert!(p.contains("To ask, call `ask_user`."), "{p}");
        assert!(
            p.contains("Never put the question in your answer instead"),
            "{p}"
        );
    }

    /// A run no person can answer is never told to ask: it picks the most
    /// likely reading and says so, the "who is asking" rule included.
    #[test]
    fn a_run_no_one_can_answer_states_its_assumption_instead_of_asking() {
        let mut i = input(&[], &[]);
        i.can_ask = false;
        let p = system_prompt(i);
        assert!(!p.contains("ask_user"), "{p}");
        assert!(!p.contains("ask which one they mean"), "{p}");
        assert!(
            p.contains("No one can answer a question during this run"),
            "{p}"
        );
        assert!(p.contains("answer the most likely reading"), "{p}");
        assert!(p.contains("state that assumption in the answer"), "{p}");
        assert!(
            p.contains("Never state a number no result returned."),
            "{p}"
        );
        assert!(p.contains("Call `chart` only"), "{p}");
        let asked = system_prompt(input(&[], &[]));
        assert!(!asked.contains("No one can answer"), "{asked}");
    }

    #[test]
    fn the_advisor_rule_appears_only_with_an_advisor() {
        let plain = system_prompt(input(&[], &[]));
        assert!(!plain.contains("Call the advisor"));
        let mut i = input(&[], &[]);
        i.advisor = true;
        let p = system_prompt(i);
        assert!(p.contains("Call the advisor only when"), "{p}");
        assert!(
            p.contains("Do not call the advisor for a direct lookup"),
            "{p}"
        );
        assert!(!p.contains("before your first query"), "{p}");
    }
}
