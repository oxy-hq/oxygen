//! One cut of an OLTP branch, as the rest of Oxy names it. Pure: building one
//! from a branch row, and re-reading that row to see whether it still holds,
//! are the store client's (`oxy_oltp::branches::cut_of`, `cut_of_env` and
//! `still_current`).

use chrono::{DateTime, FixedOffset};
use uuid::Uuid;

/// Which table a [`BranchCut`]'s row is in, and so which row the store client
/// re-reads to see whether the cut still holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutScope {
    /// `oltp_branches`: the org's shared staging branch.
    OrgBranch,
    /// `oltp_env_branches`: one custom-app environment's own branch.
    Environment,
}

/// One cut of a branch: the row, the provider's branch id, and when its data
/// was copied (`last_reset_at`, else `created_at`). A reset changes the cut;
/// a re-cut under a new id changes the id too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCut {
    pub row_id: Uuid,
    pub provider_branch_id: String,
    pub cut_at: DateTime<FixedOffset>,
    pub scope: CutScope,
}
