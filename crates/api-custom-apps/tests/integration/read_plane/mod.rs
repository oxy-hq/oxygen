//! The Oxy Function read plane (`internal-docs/custom-app-function-read-plane.md`):
//! the process's result cache through its public calls (`engine`), and the
//! route door that looks a query-mode call up (`route`).
//!
//! Until the host records what a run read (W2), no run's result is kept, so
//! the route cases seed the cache under the key a call is looked up by, as a
//! cacheable run would have stored it.

mod engine;
mod route;
