//! Tests for `seed_llm_usage.rs`: the numbers are a function of their inputs,
//! and the rows look like what the real writer leaves.

use chrono::{TimeZone, Utc};

use super::*;

fn at(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, 9, 30, 0)
        .single()
        .unwrap()
}

fn app() -> Uuid {
    Uuid::from_u128(0xA11)
}

#[test]
fn two_runs_of_the_value_function_give_the_same_numbers() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
    let a = day_usage(app(), "digest", "production", day);
    let b = day_usage(app(), "digest", "production", day);
    assert_eq!(a, b);
    let rows = |now| format!("{:?}", rows_for(app(), EXAMPLE_FUNCTIONS, "m", now));
    assert_eq!(rows(at(13)), rows(at(13)));
}

#[test]
fn the_numbers_follow_the_app_function_environment_and_day() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
    let base = day_usage(app(), "digest", "production", day);
    let other_day = day_usage(app(), "digest", "production", day.succ_opt().unwrap());
    let other_fn = day_usage(app(), "store", "production", day);
    let other_app = day_usage(Uuid::from_u128(2), "digest", "production", day);
    assert!(base != other_day && base != other_fn && base != other_app);
}

#[test]
fn the_days_are_fourteen_ending_yesterday_oldest_first() {
    let days = seeded_days(at(13));
    assert_eq!(days.len(), 14);
    assert_eq!(days[13], NaiveDate::from_ymd_opt(2026, 12, 12).unwrap());
    assert_eq!(days[0], NaiveDate::from_ymd_opt(2026, 11, 29).unwrap());
    assert!(days.windows(2).all(|w| w[1] - w[0] == Duration::days(1)));
}

#[test]
fn a_row_is_what_the_real_writer_could_have_left() {
    let mut failed_days = 0;
    let mut cache_days = 0;
    for day in seeded_days(at(13)) {
        for function in EXAMPLE_FUNCTIONS {
            for environment in ENVIRONMENTS {
                let u = day_usage(app(), function, environment, day);
                assert!(u.calls > 0 && u.failed_calls >= 0 && u.failed_calls < u.calls);
                assert!(u.input_tokens > 0 && u.output_tokens > 0);
                assert_eq!(u.last_called_at.date_naive(), day);
                failed_days += i32::from(u.failed_calls > 0);
                cache_days += i32::from(u.cache_read_tokens > 0);
            }
        }
    }
    assert!(failed_days > 0, "some days carry failed calls");
    assert!(cache_days > 0, "some days read the cache");
}

#[test]
fn rows_cover_each_function_in_both_environments_for_every_day() {
    let rows = rows_for(app(), EXAMPLE_FUNCTIONS, "claude-x", at(13));
    assert_eq!(rows.len(), EXAMPLE_FUNCTIONS.len() * 2 * 14);
}

#[test]
fn the_model_is_read_from_the_config_never_made_up() {
    let dir = std::env::temp_dir().join(format!("seed-llm-usage-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(default_model(&dir), None, "no config, no model");
    std::fs::write(
        dir.join("config.yml"),
        "models:\n  - name: fast\n    model_ref: vendor-fast-9\n  - name: other\n    model_ref: other-1\n\
         defaults:\n  agent: a.agentic.yml\n",
    )
    .unwrap();
    assert_eq!(default_model(&dir), None, "no agent file, no model");
    std::fs::write(dir.join("a.agentic.yml"), "llm:\n  ref: fast\n").unwrap();
    assert_eq!(default_model(&dir).as_deref(), Some("vendor-fast-9"));
    std::fs::write(dir.join("a.agentic.yml"), "llm:\n  ref: missing\n").unwrap();
    assert_eq!(default_model(&dir), None, "a ref with no model entry");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_examples_workspace_names_its_default_agents_model() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    assert_eq!(
        default_model(&examples).as_deref(),
        Some("claude-sonnet-4-6"),
        "examples/config.yml defaults.agent -> _analytics.agentic.yml -> llm.ref"
    );
}
