//! Kept beside the pipeline, not with `oxy_custom_apps::publish_attempts`:
//! it reads this file's header, which only this crate can `include_str!`.

use oxy_custom_apps::publish_attempts::Stage;

/// The pipeline's header names its stages in order; `Stage::ALL` must be that
/// list, so a stage added, renamed or reordered in one is in the other.
#[test]
fn the_stages_are_the_ones_the_pipeline_header_names() {
    let source = include_str!("pipeline.rs");
    let header = source
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .map(|line| line.trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join(" ");
    let expected = Stage::ALL
        .iter()
        .map(|stage| stage.name())
        .collect::<Vec<_>>()
        .join(" → ");
    assert!(
        header.contains(&expected),
        "pipeline.rs's header should name `{expected}`; it reads: {header}"
    );
}
