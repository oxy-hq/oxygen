//! How a process runs the Oxy Functions it sandboxes: the child processes of
//! `internal-docs/custom-app-function-sandbox.md`, for the orgs the
//! `fn_sandbox` flag serves (`oxy-custom-apps-isolate`, `runtime/sandbox/`).
//!
//! - `OXY_FUNCTION_WARM_SANDBOXES`: how many child processes, each with its
//!   isolate built, a process keeps ready. Unset is
//!   [`DEFAULT_WARM_SANDBOXES`]; `0` starts every child on the request path.
//!   The pool starts with the first sandboxed invocation, so a process that
//!   runs none keeps none.
//! - `OXY_FUNCTION_SANDBOX_FAIL_CLOSED`: what a sandboxed invocation does when
//!   its child cannot be started. Off (unset): it runs on an isolate thread of
//!   this process, as an unsandboxed one does, and the fallback is counted.
//!   On (`1` or `true`): it is shed when the host is out of processes or
//!   memory, and fails as a platform error otherwise. Stage 5 of the design
//!   turns it on after 14 days at 100%; until then it stays off.
//!
//! Permissive: nothing here refuses a boot, and a value it cannot read is the
//! default, with a warning.

/// Two covers a burst of two, the same as the isolate threads' pool
/// (`OXY_FUNCTION_WARM_ISOLATES`), at the memory of two idle children.
pub const DEFAULT_WARM_SANDBOXES: usize = 2;

const WARM_VAR: &str = "OXY_FUNCTION_WARM_SANDBOXES";
const FAIL_CLOSED_VAR: &str = "OXY_FUNCTION_SANDBOX_FAIL_CLOSED";

/// The sandbox settings of this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionSandboxConfig {
    /// Children kept ready with their isolates built.
    pub warm_children: usize,
    /// A child that cannot be started sheds or fails the run instead of
    /// falling back to an isolate thread.
    pub fail_closed: bool,
}

impl Default for FunctionSandboxConfig {
    fn default() -> Self {
        Self {
            warm_children: DEFAULT_WARM_SANDBOXES,
            fail_closed: false,
        }
    }
}

impl FunctionSandboxConfig {
    /// The settings from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            warm_children: parse_warm(var(WARM_VAR)),
            fail_closed: parse_fail_closed(var(FAIL_CLOSED_VAR)),
        }
    }
}

fn parse_warm(raw: Option<String>) -> usize {
    let Some(raw) = raw else {
        return DEFAULT_WARM_SANDBOXES;
    };
    raw.trim().parse::<usize>().unwrap_or_else(|_| {
        tracing::warn!(
            value = raw.as_str(),
            "{WARM_VAR}: not a whole number; using the default of {DEFAULT_WARM_SANDBOXES}"
        );
        DEFAULT_WARM_SANDBOXES
    })
}

/// Only an explicit yes turns it on: a typo leaves the fallback in place.
fn parse_fail_closed(raw: Option<String>) -> bool {
    let Some(raw) = raw else {
        return false;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => true,
        "" | "0" | "false" => false,
        _ => {
            tracing::warn!(
                value = raw.as_str(),
                "{FAIL_CLOSED_VAR}: not 1, true, 0 or false; leaving the fallback on"
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn parse_env(pairs: &[(&str, &str)]) -> FunctionSandboxConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        FunctionSandboxConfig::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn unset_keeps_two_warm_children_and_falls_back() {
        assert_eq!(parse_env(&[]), FunctionSandboxConfig::default());
        assert_eq!(parse_env(&[]).warm_children, 2);
        assert!(
            !parse_env(&[]).fail_closed,
            "fail closed is off until stage 5"
        );
    }

    #[test]
    fn the_pool_size_is_a_whole_number_or_the_default() {
        assert_eq!(parse_env(&[(WARM_VAR, "0")]).warm_children, 0);
        assert_eq!(parse_env(&[(WARM_VAR, " 5 ")]).warm_children, 5);
        for bad in ["", "-1", "two", "1.5"] {
            assert_eq!(parse_env(&[(WARM_VAR, bad)]).warm_children, 2, "{bad}");
        }
    }

    #[test]
    fn only_an_explicit_yes_closes_the_fallback() {
        for yes in ["1", "true", "TRUE", " true "] {
            assert!(parse_env(&[(FAIL_CLOSED_VAR, yes)]).fail_closed, "{yes}");
        }
        for no in ["", "0", "false", "yes", "on", "2"] {
            assert!(!parse_env(&[(FAIL_CLOSED_VAR, no)]).fail_closed, "{no}");
        }
    }
}
