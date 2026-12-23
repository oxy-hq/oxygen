//! Inbound mail: an email addressed to an app starts one of its functions
//! (`internal-docs/2026-12-11-document-intake-design.md` §5.3), mirroring the
//! webhook trigger.
//!
//! - [`parse`], [`policy`], [`input`], and [`store::plan`]: the pure steps, each
//!   with its own table of cases;
//! - [`attachment_risk`]: the attachments an app is not handed; pure;
//! - [`limits`]: how much one sender, app and org may send in an hour;
//! - [`resolve`]: who a delivery is for, from the database;
//! - [`store`]: the parts written to the app's silo;
//! - [`pipeline`]: the one entry, [`QueuedMailIntake`], the
//!   [`MailIntake`](oxy_custom_apps_runtime::mail_intake::MailIntake) port's
//!   adapter, wired by `oxy-server` into the staff routes;
//! - [`audit`]: one row per outcome, ids and reason only; [`metrics`] counts them;
//! - [`log`]: what became of each message, for the console's list; [`open`]: one
//!   message, read by a person;
//! - [`reader`]: real mail from the SES queue to the pipeline, behind a port
//!   `oxy-server` implements with SQS and S3.

mod attachment_risk;
mod audit;
mod input;
pub(crate) mod limits;
mod log;
mod metrics;
mod open;
mod parse;
mod pipeline;
mod policy;
pub mod reader;
mod resolve;
mod store;

pub use pipeline::QueuedMailIntake;
pub(crate) use resolve::ctx_mail;
