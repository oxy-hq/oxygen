//! An operator's pauses on one custom app's functions: the stored map
//! (`apps.function_pauses`), what still holds at an instant, and the
//! set / clear that return the new map.
//!
//! The map's keys are function names, plus [`APP_KEY`] (`"*"`) for the note
//! on the app-level switch (`apps.functions_paused`, which stays the switch).
//! The surface that writes it, the admission stage and the webhook intake
//! that read it all name this one type, so the rule for "does this pause
//! still hold" has one home.
//!
//! - **Expiry is a read rule.** A pause holds while `until` is in the future;
//!   at `until` itself it no longer does. Nothing has to clean an expired
//!   entry up for the door to open: every reader here asks `now`, and every
//!   write drops the entries that are past.
//! - **Reading is lenient.** A value that is not an object, or an entry that
//!   does not parse, is "no pause", never a refusal: a bad row must not stop
//!   an app's functions nor the console that reads it.
//! - **The app-level state** is the flag AND NOT an expired `"*"` note. A flag
//!   with no note (an older build, or the runbook's `-F paused=true`) holds,
//!   with nothing to say why.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::function_trigger::QueuedTrigger;

/// The key of the note on the app-level pause.
pub const APP_KEY: &str = "*";
/// How many per-function pauses one app may hold.
pub const MAX_FUNCTION_PAUSES: usize = 200;
/// The longest reason, in characters.
pub const MAX_REASON_CHARS: usize = 500;

/// What a pause holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PauseScope {
    /// Every way the function can start.
    All,
    /// Only its cron fires.
    Schedule,
}

/// One pause, as stored and as the console reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pause {
    pub scope: PauseScope,
    pub reason: String,
    pub by: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
}

impl Pause {
    /// Whether the pause still holds at `now`: no `until`, or one in the
    /// future.
    pub fn holds_at(&self, now: DateTime<Utc>) -> bool {
        self.until.is_none_or(|until| until > now)
    }
}

/// How a run started, as far as a pause's scope cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseTrigger {
    /// A cron fire.
    ScheduledFire,
    /// Anything else: a route call, a person's Run now, a webhook, an event,
    /// a task, a call.
    Other,
}

impl PauseTrigger {
    /// The trigger of a queued run. `ScheduleNow` is a person asking, so it
    /// is [`Self::Other`].
    pub fn of_queued(trigger: QueuedTrigger) -> Self {
        match trigger {
            QueuedTrigger::Cron => Self::ScheduledFire,
            _ => Self::Other,
        }
    }
}

/// Why a write was refused; `code` is the console's 400 code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PauseError {
    #[error(
        "a function name is lowercase letters, digits and hyphens, starting with a letter, at most 64 characters"
    )]
    InvalidFunctionName,
    #[error("an app holds at most {MAX_FUNCTION_PAUSES} function pauses")]
    TooManyPauses,
}

impl PauseError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidFunctionName => "invalid_function_name",
            Self::TooManyPauses => "too_many_pauses",
        }
    }
}

/// `^[a-z][a-z0-9-]{0,63}$`.
pub fn is_function_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z'))
        && name.len() <= 64
        && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// The stored map.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FunctionPauses {
    entries: BTreeMap<String, Pause>,
}

impl FunctionPauses {
    /// Read the stored value. An unreadable value, or an unreadable entry,
    /// is no pause.
    pub fn from_json(value: &Value) -> Self {
        let Some(object) = value.as_object() else {
            return Self::default();
        };
        let entries = object
            .iter()
            .filter_map(|(key, entry)| {
                let pause: Pause = serde_json::from_value(entry.clone()).ok()?;
                Some((key.clone(), pause))
            })
            .collect();
        Self { entries }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(&self.entries).unwrap_or_else(|_| Value::Object(Default::default()))
    }

    /// The note on the app-level pause, if one is stored and still holds.
    pub fn app_note(&self, now: DateTime<Utc>) -> Option<&Pause> {
        self.entries.get(APP_KEY).filter(|p| p.holds_at(now))
    }

    /// The app-level state: the flag, unless its note has expired.
    pub fn app_paused(&self, flag: bool, now: DateTime<Utc>) -> bool {
        flag && !self.app_switch_lapsed(flag, now)
    }

    /// Whether the app-level switch is stored on while its note has run out.
    /// The app runs, and only the expired note says so. Every write drops
    /// expired entries, that note included, so a write that finds this must
    /// store the switch off with it: otherwise the app would read as paused
    /// again, with no note and no end.
    pub fn app_switch_lapsed(&self, flag: bool, now: DateTime<Utc>) -> bool {
        flag && self.entries.get(APP_KEY).is_some_and(|p| !p.holds_at(now))
    }

    /// The pause that holds `function` for a run started by `trigger` at
    /// `now`: its own, unexpired, and for a `schedule` scope only against a
    /// cron fire.
    pub fn function_pause(
        &self,
        function: &str,
        trigger: PauseTrigger,
        now: DateTime<Utc>,
    ) -> Option<&Pause> {
        let pause = self.entries.get(function).filter(|p| p.holds_at(now))?;
        match (pause.scope, trigger) {
            (PauseScope::All, _) | (PauseScope::Schedule, PauseTrigger::ScheduledFire) => {
                Some(pause)
            }
            (PauseScope::Schedule, PauseTrigger::Other) => None,
        }
    }

    /// `function`'s own pause while it holds, whatever its scope: what the
    /// console shows.
    pub fn function_note(&self, function: &str, now: DateTime<Utc>) -> Option<&Pause> {
        if function == APP_KEY {
            return None;
        }
        self.entries.get(function).filter(|p| p.holds_at(now))
    }

    /// The per-function pauses that still hold.
    pub fn live_functions(&self, now: DateTime<Utc>) -> impl Iterator<Item = (&str, &Pause)> + '_ {
        self.entries
            .iter()
            .filter(move |(key, pause)| key.as_str() != APP_KEY && pause.holds_at(now))
            .map(|(key, pause)| (key.as_str(), pause))
    }

    /// How many per-function pauses still hold.
    pub fn live_function_count(&self, now: DateTime<Utc>) -> usize {
        self.live_functions(now).count()
    }

    /// The map without what has expired.
    fn live(&self, now: DateTime<Utc>) -> BTreeMap<String, Pause> {
        self.entries
            .iter()
            .filter(|(_, pause)| pause.holds_at(now))
            .map(|(key, pause)| (key.clone(), pause.clone()))
            .collect()
    }

    /// Pause `function`, replacing its entry. Expired entries are dropped.
    pub fn set_function(
        &self,
        function: &str,
        pause: Pause,
        now: DateTime<Utc>,
    ) -> Result<Self, PauseError> {
        if !is_function_name(function) {
            return Err(PauseError::InvalidFunctionName);
        }
        let mut entries = self.live(now);
        entries.insert(function.to_string(), pause);
        let count = entries.keys().filter(|k| k.as_str() != APP_KEY).count();
        if count > MAX_FUNCTION_PAUSES {
            return Err(PauseError::TooManyPauses);
        }
        Ok(Self { entries })
    }

    /// Resume `function`. Expired entries are dropped.
    pub fn clear_function(&self, function: &str, now: DateTime<Utc>) -> Self {
        let mut entries = self.live(now);
        if function != APP_KEY {
            entries.remove(function);
        }
        Self { entries }
    }

    /// Note the app-level pause (always scope `all`). Expired entries are
    /// dropped.
    pub fn set_app_note(&self, mut pause: Pause, now: DateTime<Utc>) -> Self {
        pause.scope = PauseScope::All;
        let mut entries = self.live(now);
        entries.insert(APP_KEY.to_string(), pause);
        Self { entries }
    }

    /// Drop the app-level note. Expired entries are dropped.
    pub fn clear_app_note(&self, now: DateTime<Utc>) -> Self {
        let mut entries = self.live(now);
        entries.remove(APP_KEY);
        Self { entries }
    }
}

#[cfg(test)]
#[path = "function_pauses_tests.rs"]
mod tests;
