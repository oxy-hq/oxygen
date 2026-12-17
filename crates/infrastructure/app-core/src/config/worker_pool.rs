//! Which Global-queue work a process's pool is for, as the deployment set it.
//!
//! - `OXY_WORKER_POOL`: `general` (unset) or `airway`. Set on an `oxy worker`
//!   Deployment to make it the **airway pool**: it drives the airway kinds and
//!   nothing else.
//! - `OXY_AIRWAY_POOL`: `shared` (unset) or `dedicated`. Set on every other
//!   process (the `ide`, the general workers, `serve`) once an airway pool is
//!   deployed: they then never drive an airway run, at any age.
//!
//! Strict on spelling: a value that is neither refuses the boot, naming the
//! variable, because a typo here either strands every airway run or quietly
//! keeps them on the nodes the pool exists to keep them off. What the two mean
//! together, per role, and which combinations are refused, is
//! `oxy_commands::drivers::drive_policy` (`drive_policy_for`, `check_pools`).
//! Why: `internal-docs/worker-fleet.md`, "An airway-only worker pool".

use super::ConfigError;

const WORKER_POOL_VAR: &str = "OXY_WORKER_POOL";
const AIRWAY_POOL_VAR: &str = "OXY_AIRWAY_POOL";

/// `OXY_WORKER_POOL`: the work an `oxy worker` process is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkerPool {
    /// Every kind a worker drives today (everything but a working-copy
    /// compile). The default.
    #[default]
    General,
    /// The airway kinds, and nothing else.
    Airway,
}

/// `OXY_AIRWAY_POOL`: whether airway runs have a pool of their own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AirwayPool {
    /// Any node that drives the Global queue may drive an airway run. The
    /// default.
    #[default]
    Shared,
    /// Only the airway pool drives one; this process never does.
    Dedicated,
}

/// The two settings, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerPoolConfig {
    pub worker_pool: WorkerPool,
    pub airway_pool: AirwayPool,
    /// A value the deployment set that is neither spelling: kept for
    /// [`WorkerPoolConfig::validate`] to name; the field above is then its
    /// default.
    unrecognised: Option<(&'static str, String)>,
}

impl WorkerPoolConfig {
    /// The settings from `var`, a lookup over variable names. Lenient: an
    /// unrecognised value reads as the default here and is refused by
    /// [`Self::validate`]. Blank is unset.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut unrecognised = None;
        let read = |name: &'static str| {
            let raw = var(name)?;
            let value = raw.trim().to_ascii_lowercase();
            if value.is_empty() {
                return None;
            }
            Some((name, raw, value))
        };
        let worker_pool = match read(WORKER_POOL_VAR) {
            None => WorkerPool::General,
            Some((_, _, v)) if v == "general" => WorkerPool::General,
            Some((_, _, v)) if v == "airway" => WorkerPool::Airway,
            Some((name, raw, _)) => {
                unrecognised.get_or_insert((name, raw));
                WorkerPool::General
            }
        };
        let airway_pool = match read(AIRWAY_POOL_VAR) {
            None => AirwayPool::Shared,
            Some((_, _, v)) if v == "shared" => AirwayPool::Shared,
            Some((_, _, v)) if v == "dedicated" => AirwayPool::Dedicated,
            Some((name, raw, _)) => {
                unrecognised.get_or_insert((name, raw));
                AirwayPool::Shared
            }
        };
        Self {
            worker_pool,
            airway_pool,
            unrecognised,
        }
    }

    /// Refuse a value that is neither spelling.
    pub fn validate(&self) -> Result<(), ConfigError> {
        match &self.unrecognised {
            None => Ok(()),
            Some((var, value)) => Err(ConfigError {
                var,
                value: value.clone(),
                problem: if *var == WORKER_POOL_VAR {
                    "expected `general` or `airway`".to_string()
                } else {
                    "expected `shared` or `dedicated`".to_string()
                },
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(pairs: &'static [(&'static str, &'static str)]) -> WorkerPoolConfig {
        WorkerPoolConfig::parse(&|name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    /// Unset and blank are the defaults: a deployment that sets nothing
    /// behaves as it did before either variable existed.
    #[test]
    fn unset_and_blank_are_the_defaults() {
        for cfg in [
            parse(&[]),
            parse(&[("OXY_WORKER_POOL", " "), ("OXY_AIRWAY_POOL", "")]),
        ] {
            assert_eq!(cfg.worker_pool, WorkerPool::General);
            assert_eq!(cfg.airway_pool, AirwayPool::Shared);
            assert_eq!(cfg.validate(), Ok(()));
        }
    }

    /// The names are an operator contract (charts set them), so they are
    /// spelled as literals here: a rename fails this test.
    #[test]
    fn each_value_lands_in_its_field() {
        let cfg = parse(&[("OXY_WORKER_POOL", "airway"), ("OXY_AIRWAY_POOL", "shared")]);
        assert_eq!(cfg.worker_pool, WorkerPool::Airway);
        assert_eq!(cfg.airway_pool, AirwayPool::Shared);
        let cfg = parse(&[
            ("OXY_WORKER_POOL", " General "),
            ("OXY_AIRWAY_POOL", "DEDICATED"),
        ]);
        assert_eq!(cfg.worker_pool, WorkerPool::General);
        assert_eq!(cfg.airway_pool, AirwayPool::Dedicated);
        assert_eq!(cfg.validate(), Ok(()));
    }

    /// A typo refuses the boot and names the variable: read as the default it
    /// would either strand airway runs or keep them where the pool exists to
    /// keep them off.
    #[test]
    fn an_unrecognised_value_refuses_the_boot() {
        let err = parse(&[("OXY_WORKER_POOL", "heavy")])
            .validate()
            .unwrap_err();
        assert_eq!(err.var, "OXY_WORKER_POOL");
        assert_eq!(err.value, "heavy");
        let err = parse(&[("OXY_AIRWAY_POOL", "1")]).validate().unwrap_err();
        assert_eq!(err.var, "OXY_AIRWAY_POOL");
        assert!(err.problem.contains("dedicated"), "{err}");
    }
}
