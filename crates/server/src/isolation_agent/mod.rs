//! The isolated agent task: the Claude CLI, run in an isolated environment
//! that reaches a model only through this process's model proxy.
//!
//! The first real caller of the isolation port after the probe
//! (`internal-docs/isolation-port.md`, "The model proxy"). A staff route
//! (`oxy-api-admin`'s `isolation_agent`) queues one `isolation_agent` task; its
//! executor ([`executor`]) mints a token for the run ([`crate::isolation_run_tokens`]), acquires an
//! environment whose network intent is exactly `Platform([ModelProxy])`, and
//! starts the CLI with the token on stdin. The CLI calls the proxy
//! ([`proxy`]), which resolves the workspace's key and counts every call
//! ([`usage`]).
//!
//! **Any worker serves any run.** The guest calls one address
//! (`OXY_ISOLATION_PROXY_HOST`, a Service that balances across the workers),
//! so the token is a row in Postgres, as a SHA-256 hash, with the run, org,
//! workspace, expiry and revocation ([`crate::isolation_run_tokens`]). The
//! key is never stored: each proxy resolves it from the workspace's secrets
//! for the workspace the row names, and the run's tally is summed in the row.

pub(crate) mod credential;
mod executor;
pub(crate) mod proxy;
mod scan;
mod service;
pub(crate) mod usage;

pub(crate) use executor::IsolationAgentExecutor;
pub(crate) use oxy_api_admin::isolation_agent::ISOLATION_AGENT_KIND;
pub(crate) use service::{ModelProxy, ProcessProxy, ProxySource, install};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wrapper_tests;
