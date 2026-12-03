//! A prior-year comparison's statements: each treated unit was read against its
//! own series a year earlier, so nothing untreated stood beside it.

use crate::config::{Comparison, ExperimentConfig};

pub const SAME_SEASON: &str = "The year before is a fair stand-in: whatever moved these units \
     from the weeks before the switch to the weeks after it a year ago (season, holidays, \
     weather) would have moved them the same way this year without the change.";
pub const NOTHING_ELSE_NEW: &str = "Nothing else changed between the two years only after the \
     switch: a price rise, a new menu or a competitor opening in those weeks is read as the \
     effect.";

pub fn is_prior_year(c: &ExperimentConfig) -> bool {
    c.design.comparison == Comparison::PriorYear
}

pub fn assumptions(c: &ExperimentConfig) -> Vec<String> {
    if is_prior_year(c) {
        vec![SAME_SEASON.to_string(), NOTHING_ELSE_NEW.to_string()]
    } else {
        Vec::new()
    }
}

/// What the headline is a number of, when it is read against the year before.
pub fn estimand(c: &ExperimentConfig) -> String {
    let g = c.design.grain.as_str();
    let back = match c.design.grain {
        crate::grain::Grain::Month => "12 months",
        _ => "52 weeks",
    };
    format!(
        "effect per treated unit-{g}: how much more its outcome moved across the switch than \
         its own outcome moved across the same windows a year earlier ({back} back), averaged \
         over the treated units"
    )
}
