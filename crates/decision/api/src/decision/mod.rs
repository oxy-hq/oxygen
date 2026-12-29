//! Running a decision on the durable queue ([`executor`], one `decision_run` task per run):
//! its definition from the compile boundary ([`definition`]), the decision build its module
//! comes from ([`builds`], [`locate`]), the limits it runs under ([`caps`]), what it reads first and pins
//! ([`pin`]), the engine on a blocking thread ([`engine`]) with its stop and checkpoint hooks
//! ([`hooks`]), and what it stores ([`results`], [`store`], [`detail`]). The engine reaches the
//! module behind the app-core seam through [`module`], over the wire in [`codec`]. A run is
//! started by [`start`] and read back, cancelled and drilled into by [`read`]: what the public
//! routes (`api::decision_run`) and `ctx.math` call; a comparison's or a series' runs are read
//! together by [`group`]; the workspace's runs are listed by [`list`]. A run whose task ended without
//! a terminal write is closed by [`reconcile`] when it is read or counted. A `backtest` reads
//! its window's actuals and reports against them through [`backtest`].

pub mod airdynamic_record;
pub mod backtest;
pub mod backtest_series;
pub mod builds;
pub mod caps;
pub mod codec;
pub mod comparison;
pub mod compiled;
pub mod definition;
pub mod detail;
pub mod detail_airhouse;
pub mod engine;
pub mod entities;
pub mod executor;
pub mod from_function;
pub mod group;
pub mod hooks;
pub mod inputs;
pub mod isolation;
pub mod list;
pub mod live;
pub mod live_app;
pub mod locate;
pub mod measures;
pub mod module;
pub mod payload;
pub mod pin;
pub mod reach;
pub mod read;
pub mod reconcile;
pub mod results;
pub mod retention;
mod run;
pub mod search_trace;
pub mod span;
pub mod start;
pub mod store;
#[cfg(test)]
mod tests;

pub use executor::DecisionRunExecutor;
pub use payload::{DECISION_RUN_KIND, DecisionRunPayload, Mode, RequestBudgets, RunEnvironment};
