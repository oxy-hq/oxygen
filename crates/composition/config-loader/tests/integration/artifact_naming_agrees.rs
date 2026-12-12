//! The compiled arm and the working-copy arm must derive the same name for the
//! same file, or a workspace shows different app names depending on whether it
//! has been compiled.
//!
//! `oxy_compile::compile::derive_name_from_path` is the rule the compile worker
//! writes into `*_definitions.name`. `oxy_config_loader::config::artifact_name` is the copy the
//! filesystem arm uses. Two copies drift; this is what stops them.
//!
//! It lives in core's integration group because core depends on `oxy-compile`
//! (it was `oxy-app`'s until decompose T-small, 2026-11-24).

#[test]
fn the_two_name_derivations_agree() {
    for path in [
        "agents/foo.agentic.yml",
        "views/v.view.yml",
        "topics/t.topic.yml",
        "p/x.procedure.yml",
        "p/z.automation.yml",
        "pipe/a.airway.yml",
        "worlds/flat.simulation.yml",
        "plain.yml",
        "noext",
        "",
    ] {
        assert_eq!(
            oxy_config_loader::config::artifact_name(path),
            oxy_compile::compile::derive_name_from_path(path),
            "the two name derivations disagree on `{path}`. `*_definitions.name` \
             is written by the compile worker and read back by the filesystem \
             arm's fallback — a mismatch means the same app is listed under two \
             different names depending on whether the workspace is compiled."
        );
    }
}
