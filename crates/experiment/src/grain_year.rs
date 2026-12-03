//! A year back at each grain, for `design.comparison: prior_year`. Its own
//! `impl` so `Grain`'s main one stays within the method-complexity budget.

use crate::grain::Grain;

impl Grain {
    /// Periods back to the same point a year earlier: 52 weeks at sub-month
    /// grains, so a day lands on the same weekday; 12 at month grain.
    pub fn year_back(self) -> i64 {
        match self {
            Self::Hour => 364 * 24,
            Self::Day => 364,
            Self::Week => 52,
            Self::Month => 12,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::grain::Grain;
    use chrono::{Datelike, NaiveDate};

    #[test]
    fn a_year_back_is_52_weeks_at_every_grain_but_month() {
        assert_eq!(Grain::Day.year_back(), 364);
        assert_eq!(Grain::Week.year_back(), 52);
        assert_eq!(Grain::Hour.year_back(), 364 * 24);
        assert_eq!(Grain::Month.year_back(), 12);
    }

    #[test]
    fn a_day_a_year_back_falls_on_the_same_weekday() {
        let d = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        let back = Grain::Day
            .start_of(Grain::Day.ordinal(d) - Grain::Day.year_back())
            .unwrap();
        assert_eq!(back.weekday(), d.weekday());
        assert_eq!(back, NaiveDate::from_ymd_opt(2025, 10, 6).unwrap());
    }
}
