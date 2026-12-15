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
