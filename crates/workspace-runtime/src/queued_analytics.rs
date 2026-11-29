//! An analytics run started from the queue: who it runs as, and the chat run's
//! executor.
//!
//! Two kinds of run are seeded by a request and started by whichever driver
//! claims them (`agentic_pipeline::queued_run`): a custom-app ask
//! (`oxy-api-custom-apps`'s `agent_ask::executor`) and a chat run ([`chat`]).
//! They differ in who the run is for and what its pipeline is built with,
//! which is what stays here ([`caller`], [`requester`]). The rule they share —
//! **an analytics run's pipeline starts at most once** — and the sequence that
//! enforces it (`attempt`, admission, the heartbeat and `Settled`) moved to
//! `agentic_pipeline::queued_run` in depth E6, beside the seed and the chat
//! start it pairs with.

pub mod caller;
pub mod chat;
pub mod requester;
