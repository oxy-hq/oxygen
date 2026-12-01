//! The promote checks' vocabulary and an app's settings for them, below the
//! surface that runs them (`oxy-api-custom-apps`' `custom_apps_build_checks`,
//! which re-exports both at their old paths): what a check is and where it
//! stands ([`kind`]), and whether the gate is on for an org and what one app
//! asks of it ([`settings`]).

pub mod kind;
pub mod settings;
