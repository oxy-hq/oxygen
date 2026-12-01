//! The OLTP change stream's pieces that need no web framework and no relay
//! (OLTP change stream design §5.2, §5.3): who made each change, signed
//! ([`provenance`]), and the relay's marks and lease in the platform database
//! ([`relay_marks`]). The relay itself and its sweep stay in
//! `oxy-api-custom-apps` (`oltp_changes::relay`).

pub mod provenance;
pub mod relay_marks;
