//! How a document's keys are read (DE-14). The compile reads strictly: every type is
//! `deny_unknown_fields`, so a typo fails the file. A run reads the row the compile stored,
//! which a newer binary may have written (a rollback, or a rolling deploy where an older pod
//! claims the run): there a key this binary does not know is dropped and reported by its
//! path, never a failure of every run of the decision.
//!
//! Leniently, a refused key is located by the path `serde_path_to_error` tracks (or the
//! `causal.<edge>…` prefix [`crate::spec`]'s edge reader puts in its message), removed, and
//! the read retried. Anything else that fails, or a key that cannot be located, fails as it
//! would strictly.

use serde::de::DeserializeOwned;
use serde_path_to_error::Segment;
use serde_yaml::Value;

/// At most this many keys are dropped from one read before it fails as strict would.
const MAX_IGNORED: usize = 64;

/// The mode of one parse, and what a lenient one dropped.
#[derive(Debug, Default)]
pub(crate) struct Keys {
    lenient: bool,
    pub(crate) ignored: Vec<String>,
}

impl Keys {
    pub(crate) fn strict() -> Self {
        Self::default()
    }

    pub(crate) fn lenient() -> Self {
        Self {
            lenient: true,
            ignored: vec![],
        }
    }

    /// Deserialize `value`; `at` is where it sits in the document, for the paths reported.
    pub(crate) fn read<T: DeserializeOwned>(
        &mut self,
        at: &str,
        mut value: Value,
    ) -> Result<T, serde_yaml::Error> {
        if !self.lenient {
            return serde_yaml::from_value(value);
        }
        let mut dropped = 0;
        loop {
            let e = match serde_path_to_error::deserialize::<_, T>(value.clone()) {
                Ok(t) => return Ok(t),
                Err(e) => e,
            };
            let path = segments(e.path());
            let inner = e.into_inner();
            let Some(key) = unknown_key(&inner.to_string(), path)
                .filter(|_| dropped < MAX_IGNORED)
                .and_then(|(at, field)| drop_key(&mut value, at, field))
            else {
                return Err(inner);
            };
            dropped += 1;
            let key = key.join(".");
            self.ignored.push(match at {
                "" => key,
                at => format!("{at}.{key}"),
            });
        }
    }
}

/// The path to the value that refused a key, or `None` where it cannot be followed.
fn segments(path: &serde_path_to_error::Path) -> Option<Vec<String>> {
    (path.iter())
        .map(|s| match s {
            Segment::Seq { index } => Some(index.to_string()),
            Segment::Map { key } => Some(key.clone()),
            Segment::Enum { variant } => Some(variant.clone()),
            Segment::Unknown => None,
        })
        .collect()
}

/// Where serde refused a key as unknown, if that is the error, and the key: the message's
/// own `<a.b>: ` prefix when it has one (an error raised inside a hand-written reader, which
/// names its place from the document's root), else the tracked path.
fn unknown_key(message: &str, path: Option<Vec<String>>) -> Option<(Vec<String>, String)> {
    const MARK: &str = "unknown field `";
    let at = message.find(MARK)?;
    let rest = &message[at + MARK.len()..];
    let field = &rest[..rest.find('`')?];
    let place = match message[..at].strip_suffix(": ") {
        Some(prefix) => split_path(prefix),
        None if at == 0 => path?,
        None => return None,
    };
    Some((place, field.to_string()))
}

/// Remove the refused key and answer its path. `place` usually ends at the key itself
/// (`serde_path_to_error` records a map key before reading it), but stops at its container
/// where serde buffered the container first (an internally tagged enum, `ParameterSpec`). The
/// key inside `place` is tried first, so a container named like the key is never dropped
/// while the key is there to drop.
fn drop_key(value: &mut Value, place: Vec<String>, field: String) -> Option<Vec<String>> {
    let mut inside = place.clone();
    inside.push(field.clone());
    if remove(value, &inside) {
        return Some(inside);
    }
    let at_key = place.last() == Some(&field);
    (at_key && remove(value, &place)).then_some(place)
}

/// `causal.e1.across[0].x` as its segments.
fn split_path(p: &str) -> Vec<String> {
    (p.split(['.', '[']))
        .map(|s| s.trim_end_matches(']').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Remove the key at `path`; `false` when the path does not lead to it.
fn remove(value: &mut Value, path: &[String]) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut at = value;
    for seg in parents {
        let next = match at {
            Value::Mapping(m) => m.get_mut(seg.as_str()),
            Value::Sequence(s) => seg.parse::<usize>().ok().and_then(|i| s.get_mut(i)),
            _ => None,
        };
        let Some(next) = next else { return false };
        at = next;
    }
    at.as_mapping_mut()
        .is_some_and(|m| m.remove(last.as_str()).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(p: &str) -> Vec<String> {
        split_path(p)
    }

    #[test]
    fn an_unknown_key_is_located_by_the_message_prefix_or_the_tracked_path() {
        let tracked = Some(path("goal.tolerance"));
        let k = |m: &str| unknown_key(m, tracked.clone());
        assert_eq!(
            k("unknown field `tolerance`, expected `maximize`"),
            Some((path("goal.tolerance"), "tolerance".into()))
        );
        assert_eq!(
            k("causal.e1.across[0].x: unknown field `x`, expected `of`"),
            Some((path("causal.e1.across.0.x"), "x".into()))
        );
        assert_eq!(k("missing field `goal`"), None);
        assert_eq!(unknown_key("unknown field `x`", None), None);
    }

    #[test]
    fn the_key_inside_the_place_is_dropped_before_a_container_of_the_same_name() {
        let doc = "goal: { tolerance: 1 }\nparameters: { unit: { type: number, unit: usd } }";
        let mut v: Value = serde_yaml::from_str(doc).unwrap();
        // Tracked to the key itself.
        let at = drop_key(&mut v, path("goal.tolerance"), "tolerance".into());
        assert_eq!(at, Some(path("goal.tolerance")));
        // Tracked to a buffered container that shares the key's name: its key goes, it stays.
        let at = drop_key(&mut v, path("parameters.unit"), "unit".into());
        assert_eq!(at, Some(path("parameters.unit.unit")));
        assert!(v["parameters"]["unit"]["type"].is_string());
        // Neither leads to it.
        assert_eq!(drop_key(&mut v, path("goal"), "other".into()), None);
    }

    #[test]
    fn a_path_that_does_not_lead_to_the_key_removes_nothing() {
        let mut v: Value = serde_yaml::from_str("a: { b: 1 }\nl: [{ c: 2 }]").unwrap();
        assert!(!remove(&mut v, &["a".into(), "c".into()]));
        assert!(!remove(&mut v, &["l".into(), "1".into(), "c".into()]));
        assert!(remove(&mut v, &["l".into(), "0".into(), "c".into()]));
        assert!(remove(&mut v, &["a".into(), "b".into()]));
    }
}
