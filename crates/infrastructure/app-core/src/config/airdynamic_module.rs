//! `OXY_AIRDYNAMIC_MODULE_HEAP_MB` and `OXY_AIRDYNAMIC_MODULE_SECS`: the limits an Airdynamic
//! world module's call runs under (`oxy-api-airdynamic`, `module`): its isolate's heap
//! ceiling and one export call's wall time, after which the watchdog terminates it.
//!
//! Permissive: unset, `0` or anything not a whole number is the default (with a warning for
//! a value that will not parse), so a typo never removes a limit. A heap below
//! [`MIN_HEAP_MB`] is raised to it (with a warning): an isolate cannot start under it, and a
//! module that cannot start would be retried forever. Nothing here refuses a boot.

/// The heap ceiling when the deployment says nothing, in MiB.
pub const DEFAULT_HEAP_MB: u32 = 512;
/// The smallest heap an isolate starts with, in MiB. The same value as
/// `oxy-custom-apps-isolate`'s `MIN_SESSION_HEAP_MB` (`runtime/isolate_limits.rs`), which
/// this crate may not name (the isolate depends on it); change both together.
pub const MIN_HEAP_MB: u32 = 16;
/// One export call's time limit when the deployment says nothing, in seconds.
pub const DEFAULT_CALL_SECS: u64 = 300;

const HEAP_VAR: &str = "OXY_AIRDYNAMIC_MODULE_HEAP_MB";
const SECS_VAR: &str = "OXY_AIRDYNAMIC_MODULE_SECS";

/// What the deployment says about world module calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AirdynamicModuleConfig {
    pub heap_mb: u32,
    pub call_secs: u64,
}

impl AirdynamicModuleConfig {
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            heap_mb: at_least_min_heap(positive(var, HEAP_VAR).unwrap_or(DEFAULT_HEAP_MB)),
            call_secs: positive(var, SECS_VAR).unwrap_or(DEFAULT_CALL_SECS),
        }
    }
}

fn at_least_min_heap(heap_mb: u32) -> u32 {
    if heap_mb < MIN_HEAP_MB {
        tracing::warn!(
            heap_mb,
            "{HEAP_VAR}: below the {MIN_HEAP_MB} MiB an isolate needs; using {MIN_HEAP_MB}"
        );
    }
    heap_mb.max(MIN_HEAP_MB)
}

fn positive<N>(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<N>
where
    N: std::str::FromStr + Default + PartialOrd,
{
    let raw = var(name)?;
    match raw.trim().parse::<N>() {
        Ok(n) if n > N::default() => Some(n),
        _ => {
            tracing::warn!(
                value = raw.as_str(),
                "{name}: not a positive whole number; using the default"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> AirdynamicModuleConfig {
        AirdynamicModuleConfig::parse(&|name| {
            (pairs.iter())
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn unset_zero_or_garbage_is_the_default() {
        let d = AirdynamicModuleConfig {
            heap_mb: DEFAULT_HEAP_MB,
            call_secs: DEFAULT_CALL_SECS,
        };
        assert_eq!(parse(&[]), d);
        assert_eq!(parse(&[(HEAP_VAR, "0"), (SECS_VAR, "soon")]), d);
    }

    #[test]
    fn a_heap_below_the_isolate_minimum_is_raised_to_it() {
        assert_eq!(parse(&[(HEAP_VAR, "8")]).heap_mb, MIN_HEAP_MB);
        assert_eq!(parse(&[(HEAP_VAR, "1")]).heap_mb, 16);
        assert_eq!(parse(&[(HEAP_VAR, "16")]).heap_mb, 16);
        assert_eq!(parse(&[(HEAP_VAR, "17")]).heap_mb, 17);
    }

    #[test]
    fn positive_values_are_the_limits() {
        let c = parse(&[(HEAP_VAR, " 256 "), (SECS_VAR, "60")]);
        assert_eq!((c.heap_mb, c.call_secs), (256, 60));
    }
}
