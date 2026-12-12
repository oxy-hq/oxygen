//! A prior-year comparison's report: its assumptions and estimand, and no
//! projection onto units that were never untreated.

use super::prior_year::{NOTHING_ELSE_NEW, SAME_SEASON};
use super::tests::Case;
use crate::config::{Assignment, Comparison};

fn prior_year_case() -> Case {
    let mut c = Case::new();
    c.cfg.design.assignment = Assignment::Observed;
    c.cfg.design.comparison = Comparison::PriorYear;
    c.retrospective = true;
    c
}

#[test]
fn a_prior_year_report_says_so_states_its_assumptions_and_projects_nothing() {
    let v = prior_year_case().build();
    assert!(v.assumptions.contains(&SAME_SEASON.to_string()));
    assert!(v.assumptions.contains(&NOTHING_ELSE_NEW.to_string()));
    assert!(v.estimand.contains("a year earlier"), "{}", v.estimand);
    assert!(v.projection.is_none());
    assert!(v.treated_total.is_some());
}

#[test]
fn a_report_against_untreated_units_states_none_of_it() {
    let v = Case::new().build();
    assert!(!v.assumptions.contains(&SAME_SEASON.to_string()));
    assert!(!v.estimand.contains("a year earlier"));
}
