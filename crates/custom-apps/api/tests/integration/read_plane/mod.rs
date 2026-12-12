//! The Oxy Function read plane (`internal-docs/custom-app-function-read-plane.md`):
//! the process's result cache through its public calls (`engine`), and the
//! route door that looks a query-mode call up (`route`).
//!
//! A new build's runs are not kept until it has settled (a second or more),
//! so the route cases seed the cache under the key a call is looked up by, as
//! a settled cacheable run would have stored it.

mod end_to_end;
mod engine;
mod route;
