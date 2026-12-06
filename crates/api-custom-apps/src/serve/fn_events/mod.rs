//! The read plane's fan-out into each process, and from there to the browser
//! (`internal-docs/custom-app-function-read-plane.md`, "Fan-out").
//!
//! | Module | Holds |
//! | --- | --- |
//! | [`listener`] | this process's `LISTEN oxy_fn_read_plane` connection, opened at boot |
//! | [`bus`] | this process's `__oxy/fn-events` subscribers, by project |
//! | [`stream`] | one stream: `open`, then `invalidate` and `reset`, framed as SSE |
//! | [`handler`] | `GET …/__oxy/fn-events` (H6), answered in the reserved namespace |
//!
//! Every invalidation reaches every process through `NOTIFY`, the sending
//! process's own included, so a process applies each one once: to its result
//! cache (`read_plane::apply`) and to its streams, which tell the browser the
//! tags of the relations, as this app and environment name them.
//!
//! Correctness rule 13: a result may be served from a process's cache only
//! while its listener is attached. `NOTIFY` is not queued for a session that
//! is not listening, so the listener says so on every detach
//! (`read_plane::set_listener_attached(false)`), and on every attach first
//! drops the whole cache (`read_plane::reset`) and moves its epoch, which every
//! stream reports as `reset`.

pub mod bus;
pub mod handler;
pub mod listener;
pub mod stream;
