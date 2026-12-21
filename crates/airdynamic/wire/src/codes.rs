//! Persisted `u8` codes. They match `@oxy-hq/sdk/airdynamic`; never renumber.

/// A code byte with no variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unknown code {0}")]
pub struct UnknownCode(pub u8);

macro_rules! code_enum {
    ($(#[$m:meta])* $name:ident { $($var:ident = $n:literal),+ $(,)? }) => {
        $(#[$m])*
        #[repr(u8)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($var = $n),+ }

        impl TryFrom<u8> for $name {
            type Error = UnknownCode;
            fn try_from(v: u8) -> Result<Self, UnknownCode> {
                match v { $($n => Ok(Self::$var),)+ other => Err(UnknownCode(other)) }
            }
        }
    };
}

code_enum!(
    /// How an observation was censored.
    CensorKind { Exact = 0, Right = 1, Left = 2, Interval = 3, Missing = 4, Closed = 5, Unsettled = 6 }
);
code_enum!(
    /// Whether an observation fell inside a predicted interval.
    CoverState { In = 0, Out = 1, Indet = 2 }
);
code_enum!(
    /// The verdict on a miss.
    Verdict { ModelWrong = 0, DecisionWrong = 1, AcceptedRisk = 2 }
);
code_enum!(
    /// Direction of a change.
    Dir { Up = 0, Down = 1 }
);
code_enum!(
    /// Whether a detector event opens or closes.
    HitKind { Open = 0, Close = 1 }
);
code_enum!(
    /// Whether a run scores the real world or a simulation. Hashed into a prediction id by
    /// its [`WorldKind::as_str`] name.
    WorldKind { Real = 0, Sim = 1 }
);

impl WorldKind {
    /// The name a prediction id hashes: `"real"` or `"sim"`. Never rename.
    pub fn as_str(self) -> &'static str {
        match self {
            WorldKind::Real => "real",
            WorldKind::Sim => "sim",
        }
    }
}

code_enum!(
    /// What a data check found. Persisted in `checks` rows; never renumber.
    CheckCode {
        Unsettled = 0, Closed = 1, Missing = 2, AfterSettled = 3, Leak = 4,
        MutatedDecision = 5, MutatedFirstSeen = 6, LowCoverage = 7, Concentration = 8,
        SupportViolation = 9, SupportUnfitted = 10, InvalidRow = 11, Unchanged = 12,
        StateMissing = 13
    }
);

impl CheckCode {
    /// The snake_case name the HTTP and SDK surfaces carry. Never rename.
    pub fn as_str(self) -> &'static str {
        match self {
            CheckCode::Unsettled => "unsettled",
            CheckCode::Closed => "closed",
            CheckCode::Missing => "missing",
            CheckCode::AfterSettled => "after_settled",
            CheckCode::Leak => "leak",
            CheckCode::MutatedDecision => "mutated_decision",
            CheckCode::MutatedFirstSeen => "mutated_first_seen",
            CheckCode::LowCoverage => "low_coverage",
            CheckCode::Concentration => "concentration",
            CheckCode::SupportViolation => "support_violation",
            CheckCode::SupportUnfitted => "support_unfitted",
            CheckCode::InvalidRow => "invalid_row",
            CheckCode::Unchanged => "unchanged",
            CheckCode::StateMissing => "state_missing",
        }
    }
}

/// What a per-level score row measures (design §10.2 `score_levels.metric`). Stored by name,
/// not by code; `score_levels` rows sort `Pinball` before `Coverage`, so keep the order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LevelMetric {
    Pinball,
    Coverage,
}

impl LevelMetric {
    /// The stored name. Never rename.
    pub fn as_str(self) -> &'static str {
        match self {
            LevelMetric::Pinball => "pinball",
            LevelMetric::Coverage => "coverage",
        }
    }
}

code_enum!(
    /// Where a prediction came from (design §10.2 `predictions.source`).
    PredictionSource { HostOp = 0, Http = 1, Warehouse = 2, Twin = 3, Oxygen = 4 }
);

impl PredictionSource {
    /// The stored name. Never rename.
    pub fn as_str(self) -> &'static str {
        match self {
            PredictionSource::HostOp => "host_op",
            PredictionSource::Http => "http",
            PredictionSource::Warehouse => "warehouse",
            PredictionSource::Twin => "twin",
            PredictionSource::Oxygen => "oxygen",
        }
    }
}
