//! Refusals about `design.comparison: prior_year`.
//!
//! Each treated unit is read against its own series a year earlier, so the
//! design is a waves design over units read one by one: no fleet alternation,
//! no blocking by baseline volume, and no groups summed under `assign_by`
//! (a group's members a year ago need not be its members now).

use super::ConfigError;
use crate::config::{Assignment, Comparison, ExperimentConfig};

pub(super) fn check_prior_year(c: &ExperimentConfig, out: &mut Vec<ConfigError>) {
    let d = &c.design;
    if d.comparison != Comparison::PriorYear {
        return;
    }
    if d.assignment != Assignment::Observed {
        out.push(ConfigError::PriorYearNeedsObserved);
    }
    for (set, with) in [
        (d.switchback.is_some(), "design.switchback"),
        (d.strata.is_some(), "design.strata"),
        (c.assign_by.is_some(), "assign_by"),
    ] {
        if set {
            out.push(ConfigError::PriorYearWith { with });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::config::{Assignment, Comparison, ExperimentConfig};
    use crate::test_fixtures::{full, observed};
    use crate::validate::{ConfigError, validate_static};

    fn prior_year() -> ExperimentConfig {
        let mut c = observed();
        c.design.comparison = Comparison::PriorYear;
        c
    }

    #[test]
    fn an_observed_prior_year_design_is_valid_and_round_trips() {
        let c = prior_year();
        assert_eq!(validate_static(&c), vec![]);
        let yaml = serde_yaml::to_string(&c).unwrap();
        assert!(yaml.contains("comparison: prior_year"), "{yaml}");
        let back: ExperimentConfig = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(back.design.comparison, Comparison::PriorYear);
    }

    #[test]
    fn a_randomised_prior_year_design_is_refused() {
        let mut c = full();
        c.design.comparison = Comparison::PriorYear;
        assert_eq!(c.design.assignment, Assignment::Randomised);
        let errs = validate_static(&c);
        assert!(
            errs.contains(&ConfigError::PriorYearNeedsObserved),
            "{errs:?}"
        );
        assert!(
            errs.contains(&ConfigError::PriorYearWith {
                with: "design.strata"
            }),
            "{errs:?}"
        );
    }

    #[test]
    fn groups_summed_under_assign_by_are_refused() {
        let mut c = prior_year();
        c.assign_by = Some("store.region".into());
        let errs = validate_static(&c);
        assert!(
            errs.contains(&ConfigError::PriorYearWith { with: "assign_by" }),
            "{errs:?}"
        );
    }
}
