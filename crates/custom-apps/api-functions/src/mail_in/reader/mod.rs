//! The queue reader: real mail from AWS to the intake (spec §10).
//!
//! SES stores each raw message in a bucket and publishes a notice, SNS hands
//! it to an SQS queue, and this reader turns each notice into one
//! [`MailIntake::receive`](oxy_custom_apps_runtime::mail_intake::MailIntake)
//! per in-domain recipient. It adds nothing a function can see.
//!
//! - [`source`]: the port onto the queue and the bucket; the production
//!   adapter is `oxy-server`'s, the tests' is `fake`;
//! - `notice`: a queue body read into what the reader needs (pure);
//! - [`reader`]: one batch handled;
//! - [`run`]: the loop, with the hourly held-mail sweep.

mod notice;
mod reader;
mod run;
pub mod source;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod reader_tests;

pub use reader::{BatchReport, MailReader, ReaderConfig};
pub use run::run;
