//! `OXY_WORKER_EXECUTION_LIMITS`: whether a worker ends a task that outlives
//! its kind's execution limit (`internal-docs/worker-fleet.md`, "Every attempt
//! has an execution limit").
//!
//! Unset is on. `off`, `0` or `false` runs every task with no limit, as before
//! limits existed: the kill switch for a limit that turns out to fail healthy
//! work. Anything else is on, with a warning: a typo never turns the limits
//! off.
//!
//! Permissive: nothing here refuses a boot.

const VAR: &str = "OXY_WORKER_EXECUTION_LIMITS";

/// Whether execution limits are on, from `var`, a lookup over variable names.
pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> bool {
    let Some(raw) = var(VAR) else {
        return true;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "0" | "false" => false,
        "" | "on" | "1" | "true" => true,
        _ => {
            tracing::warn!(
                value = raw.as_str(),
                "{VAR}: expected `off` or `on`; keeping execution limits on"
            );
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_env(value: Option<&str>) -> bool {
        parse(&|name| {
            assert_eq!(name, VAR);
            value.map(str::to_string)
        })
    }

    #[test]
    fn limits_are_on_unless_the_deployment_says_off() {
        assert!(parse_env(None));
        for off in ["off", " OFF ", "0", "false"] {
            assert!(!parse_env(Some(off)), "{off}");
        }
        for on in ["", "on", "1", "true", "offf", "no", "6h"] {
            assert!(parse_env(Some(on)), "{on}");
        }
    }
}
