//! The completion policy and the delegation resolver: what the coordinator asks
//! a domain when a task finishes or a parent resumes, and how a delegation
//! target becomes a task spec. Pure vocabulary, so it lives in the kernel
//! (`agentic_core::completion_policy`, domain AC1a) where a domain names it
//! without the runtime; re-exported here at the old path.

pub use agentic_core::completion_policy::*;
