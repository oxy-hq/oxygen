//! The manifest's `"shared": true` env keys: the vocabulary and the conflict
//! rule are `oxy-custom-apps`' (`shared_env`, domain CA3), re-exported here;
//! what this module adds reads what production serves ([`production`]).

mod production;

pub(crate) use oxy_custom_apps::shared_env::*;
pub(crate) use production::{check_publish, effective_shared_env};
