//! Platform notices, the vocabulary: the closed list of `oxy.*` kinds and what
//! each one is about ([`kinds`]), and the driver port another context raises
//! one through ([`port`]). The write is the domain core's
//! (`oxy_notifications::platform`).

pub mod kinds;
pub mod port;

pub use port::{
    FailedProductionCheck, NoPlatformNotices, NoticeError, OrgStanding, PlatformNotices,
    PlatformSent,
};
