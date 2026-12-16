/// A kernel refused its input.
#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("length mismatch: {what} expected {expected}, got {got}")]
    Shape {
        what: &'static str,
        expected: usize,
        got: usize,
    },
    #[error("row {row}: {reason}")]
    InvalidRow { row: usize, reason: &'static str },
    #[error("invalid parameter: {0}")]
    Param(&'static str),
}

pub type KResult<T> = Result<T, KernelError>;

impl KernelError {
    /// A length mismatch: `what` should have had `expected` entries and had `got`.
    pub fn shape(what: &'static str, expected: usize, got: usize) -> Self {
        Self::Shape {
            what,
            expected,
            got,
        }
    }
}

/// `Ok` when `got == expected`, else [`KernelError::shape`].
pub fn check_len(what: &'static str, expected: usize, got: usize) -> KResult<()> {
    if expected == got {
        Ok(())
    } else {
        Err(KernelError::shape(what, expected, got))
    }
}

/// Row `i` as the `u32` a [`RowIssue`] or a hit stores; past `u32::MAX` it is `InvalidRow`.
pub fn row_u32(i: usize) -> KResult<u32> {
    u32::try_from(i).map_err(|_| KernelError::InvalidRow {
        row: i,
        reason: "row index exceeds u32",
    })
}

/// A per-row problem found while validating a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowIssue {
    pub row: u32,
    pub code: IssueCode,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueCode {
    NanValue = 0,
    LoAboveHi = 1,
    NonMonotoneQuantiles = 2,
    QuantileOutsideSupport = 3,
    ObsOutsideSupport = 4,
    Leak = 5,
    AfterSettled = 6,
    /// The target step is before the issue step.
    NegativeHorizon = 7,
    /// Rows of one call share a prediction id but differ.
    DuplicateId = 8,
}

impl IssueCode {
    /// A short reason, for an `InvalidRow` raised from this issue.
    pub fn reason(self) -> &'static str {
        match self {
            IssueCode::NanValue => "NaN value",
            IssueCode::LoAboveHi => "lo above hi",
            IssueCode::NonMonotoneQuantiles => "quantiles not non-decreasing",
            IssueCode::QuantileOutsideSupport => "quantile outside the support",
            IssueCode::ObsOutsideSupport => "observation outside the support",
            IssueCode::Leak => "available after issue",
            IssueCode::AfterSettled => "after settlement, not unsettled",
            IssueCode::NegativeHorizon => "target before the issue step",
            IssueCode::DuplicateId => "rows share a prediction id but differ",
        }
    }
}
