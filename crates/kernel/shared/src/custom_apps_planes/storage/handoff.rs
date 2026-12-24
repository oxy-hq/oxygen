//! Files one app hands to another with a call (`ctx.apps.call` and
//! `ctx.apps.send` with `{ files }`): where the copies go and what the callee
//! is told about them. Pure, so the host that copies, the relay's delivery that
//! checks and the runtime that shows `ctx.caller.files` agree on one shape.
//!
//! The host copies each file into the **callee's** own silo, in the call's
//! environment, at `from/<sender slug>/<handoff id>/<n>-<safe name>`. The id is
//! new for every call; for a send it is the event's id, which the same `key`
//! gives again, so a repeated send names the same copies. The callee reads them
//! with its own `ctx.storage`; neither app can name the other's objects.
//!
//! **A key list that crossed an app's own store is not trusted.** A send waits
//! in the org's OLTP store, so its delivery asks [`Handoff::holds`] of every key
//! before the function runs: a key anywhere but under this sender's prefix for
//! this event is refused.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Silo, clean_segment};
use crate::custom_app_environment::AppEnvironment;

/// The first segment of every handed file's key in the callee's storage.
pub const HANDOFF_ROOT: &str = "from";
/// The most files one call or send carries.
pub const MAX_HANDED_FILES: usize = 20;
/// The most bytes one call or send carries, all its files together.
pub const MAX_HANDED_BYTES: u64 = 50 * 1024 * 1024;
/// The longest `contentType` handed on; past it the type is guessed from the
/// name.
pub const MAX_CONTENT_TYPE_CHARS: usize = 200;
/// The longest safe name in a key, short enough that `<n>-<name>` is a segment
/// the storage plane leaves as it is.
const MAX_SAFE_NAME: usize = 110;
/// The longest `name` the callee is shown.
const MAX_SHOWN_NAME: usize = 200;
/// The longest extension kept when a name is cut.
const MAX_EXTENSION: usize = 16;

/// One entry of `ctx.caller.files`: a copy in the callee's own storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandedFile {
    /// The key the callee reads it by.
    pub key: String,
    /// What the file is called ([`shown_name`]): the name kept with the sender's
    /// object, else the last part of the key the sender named.
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

/// One call's or send's files: whose storage they go to, who sent them and the
/// id that keeps them apart from every other handoff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    silo: Silo,
    sender: String,
    id: Uuid,
}

impl Handoff {
    /// The handoff `id` from the app `sender` (its slug) to the app `callee` in
    /// `environment`.
    pub fn new(callee: Uuid, environment: &AppEnvironment, sender: &str, id: Uuid) -> Self {
        Self {
            // The copies live in the environment's own silo and nowhere else.
            silo: Silo::for_environment(callee, environment).without_fallback(),
            sender: clean_segment(sender),
            id,
        }
    }

    /// The callee's silo the copies go to.
    pub fn silo(&self) -> &Silo {
        &self.silo
    }

    /// Every key of this handoff starts with this.
    pub fn prefix(&self) -> String {
        self.silo
            .key(&format!("{HANDOFF_ROOT}/{}/{}/", self.sender, self.id))
    }

    /// The key of the `n`th file (from 1), which the sender keeps at
    /// `source_key`. Two files of one name differ by `n`.
    pub fn key(&self, n: usize, source_key: &str) -> String {
        format!("{}{n}-{}", self.prefix(), safe_name(last_part(source_key)))
    }

    /// Whether `key` names a file of this handoff: directly under its prefix, a
    /// name with no `/`, and not a step up or in place.
    pub fn holds(&self, key: &str) -> bool {
        key.strip_prefix(self.prefix().as_str())
            .is_some_and(|name| {
                !name.is_empty() && name != "." && name != ".." && !name.contains('/')
            })
    }
}

/// What the callee is told a file is called. `given` is the name kept with the
/// sender's object, else the sender's key. Either is the sender's to choose, so
/// control characters are dropped (`jsonb` holds no NUL), only what follows the
/// last `/` or `\` is left, and it is cut to a length worth showing.
pub fn shown_name(given: &str) -> String {
    let clean: String = given.chars().filter(|c| !c.is_control()).collect();
    let last = clean.rsplit(['/', '\\']).next().unwrap_or_default();
    match last.trim() {
        "" | "." | ".." => "file".to_string(),
        name => name.chars().take(MAX_SHOWN_NAME).collect(),
    }
}

/// A [`shown_name`] that takes the most room as JSON, for measuring a list
/// before its files are read: [`MAX_SHOWN_NAME`] characters of four bytes. What
/// JSON writes longer than that, a control character's escape, is never kept.
pub fn longest_shown_name() -> String {
    "\u{10000}".repeat(MAX_SHOWN_NAME)
}

fn last_part(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// `name` as one key segment: the storage plane's safe characters, never empty,
/// and cut in its stem so the extension (what a type is guessed from) stays.
fn safe_name(name: &str) -> String {
    let mut safe = clean_segment(name.trim());
    if safe.len() > MAX_SAFE_NAME {
        // ASCII by now, so a byte index is a character boundary.
        let extension = safe
            .rsplit_once('.')
            .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext.len() <= MAX_EXTENSION)
            .map(|(_, ext)| format!(".{ext}"))
            .unwrap_or_default();
        safe.truncate(MAX_SAFE_NAME - extension.len());
        safe.push_str(&extension);
    }
    if safe.is_empty() {
        safe.push_str("file");
    }
    safe
}

#[cfg(test)]
mod tests;
