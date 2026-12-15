//! `OXY_FUNCTION_CPU_LIMIT_MS`: how much CPU time one Oxy Function invocation
//! may use before its isolate is terminated
//! (`oxy-custom-apps-isolate`, `runtime/cpu_time.rs`).
//!
//! Unset is [`DEFAULT_FUNCTION_CPU_LIMIT_MS`]. `0` disables the limit, leaving
//! the wall-clock timeout as the only bound. A positive whole number of
//! milliseconds is the limit. Anything else is the default, with a warning: a
//! typo never turns the limit off.
//!
//! Permissive: nothing here refuses a boot.

/// CPU time one invocation may use when the deployment says nothing: 30 s,
/// Cloudflare Workers' default on paid plans. A published number, as the heap
/// ceiling is, so an app author who hits it can look up what it means. Loose
/// on purpose ("Ship loose, measure, then tighten",
/// `internal-docs/custom-app-isolate-limits.md`): the default wall-clock
/// timeout is 10 s, so this binds only a function given a longer one.
pub const DEFAULT_FUNCTION_CPU_LIMIT_MS: u64 = 30_000;

const VAR: &str = "OXY_FUNCTION_CPU_LIMIT_MS";

/// The limit in milliseconds, from `var`, a lookup over variable names.
/// `None` when the deployment turned it off.
pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Option<u64> {
    let Some(raw) = var(VAR) else {
        return Some(DEFAULT_FUNCTION_CPU_LIMIT_MS);
    };
    match raw.trim().parse::<u64>() {
        Ok(0) => None,
        Ok(ms) => Some(ms),
        Err(_) => {
            tracing::warn!(
                value = raw.as_str(),
                "{VAR}: not a whole number of milliseconds; using the default of \
                 {DEFAULT_FUNCTION_CPU_LIMIT_MS}"
            );
            Some(DEFAULT_FUNCTION_CPU_LIMIT_MS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_env(value: Option<&str>) -> Option<u64> {
        parse(&|name| {
            assert_eq!(name, VAR);
            value.map(str::to_string)
        })
    }

    #[test]
    fn the_limit_is_the_default_unless_a_whole_number_says_otherwise() {
        assert_eq!(parse_env(None), Some(30_000));
        assert_eq!(parse_env(Some("0")), None, "0 is off");
        assert_eq!(parse_env(Some(" 250 ")), Some(250));
        for bad in ["", "-1", "1.5", "30s", "soon"] {
            assert_eq!(parse_env(Some(bad)), Some(30_000), "{bad}");
        }
    }
}
