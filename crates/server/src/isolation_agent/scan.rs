//! A pass over a request body that finds a `url` or `file` source without
//! building the body in memory: serde walks the bytes and every value that is
//! not a key, a `type` string or a container is skipped as it is read. The
//! cost is the body's own size, not a multiple of it, however a guest shapes
//! it (deep, wide or full of tiny values). A body that does not parse, or
//! nests past serde_json's recursion limit, is refused too.

use std::borrow::Cow;
use std::fmt;

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

/// Why `body` may not be forwarded, if it asks the provider to reach out for
/// the guest: a top-level `mcp_servers` or `container`, a top-level tool whose
/// `type` is not `custom` (web search or fetch, code execution), or a `source`
/// object, anywhere, whose `type` is `url` or `file` (the provider would fetch
/// it from a host the request names). `Err` when the body is not JSON or is
/// nested too deep.
pub fn refusal(body: &[u8]) -> Result<Option<&'static str>, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(body);
    let found = Scan::TOP.deserialize(&mut de)?;
    de.end()?;
    Ok(found)
}

const SERVER_TOOLS: &str = "provider-side tools are not available here";
const CONNECTORS: &str = "mcp_servers and container are not available here";
const REMOTE: &str = "url and file sources are not available here";

/// What the value being read is, for what a `type` key in it means.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Other,
    /// The object under a `source` key.
    Source,
    /// An element of the top-level `tools` array.
    Tool,
}

#[derive(Clone, Copy)]
struct Scan {
    kind: Kind,
    /// This value is the request itself.
    top: bool,
    /// This value is the top-level `tools` array.
    tools: bool,
}

impl Scan {
    const TOP: Scan = Scan {
        kind: Kind::Other,
        top: true,
        tools: false,
    };
    const OTHER: Scan = Scan {
        kind: Kind::Other,
        top: false,
        tools: false,
    };
}

impl<'de> DeserializeSeed<'de> for Scan {
    type Value = Option<&'static str>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Scan {
    type Value = Option<&'static str>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let kind = if self.tools { Kind::Tool } else { Kind::Other };
        let element = Scan {
            kind,
            top: false,
            tools: false,
        };
        let mut found = None;
        while let Some(item) = seq.next_element_seed(element)? {
            found = found.or(item);
        }
        Ok(found)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            let key: &str = key.as_ref();
            let next = match (self.kind, key) {
                (Kind::Source, "type") => {
                    let ty = map.next_value::<Cow<'de, str>>()?;
                    matches!(ty.as_ref(), "url" | "file").then_some(REMOTE)
                }
                (Kind::Tool, "type") => {
                    let ty = map.next_value::<Cow<'de, str>>()?;
                    (ty != "custom").then_some(SERVER_TOOLS)
                }
                _ if self.top && matches!(key, "mcp_servers" | "container") => {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    Some(CONNECTORS)
                }
                _ => {
                    let kind = if key == "source" {
                        Kind::Source
                    } else {
                        Kind::Other
                    };
                    let tools = self.top && key == "tools";
                    map.next_value_seed(Scan {
                        kind,
                        top: false,
                        tools,
                    })?
                }
            };
            found = found.or(next);
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::{CONNECTORS, REMOTE, SERVER_TOOLS, refusal};

    fn scan(s: &str) -> Option<&'static str> {
        refusal(s.as_bytes()).unwrap()
    }

    #[test]
    fn a_url_or_file_source_is_found_wherever_it_sits() {
        assert_eq!(
            scan(
                r#"{"messages":[{"content":[{"type":"image","source":{"type":"url","url":"https://x"}}]}]}"#
            ),
            Some(REMOTE)
        );
        assert_eq!(
            scan(
                r#"{"a":[{"content":[{"type":"document","source":{"type":"file","file_id":"f"}}]}]}"#
            ),
            Some(REMOTE)
        );
        assert_eq!(
            scan(r#"{"source":{"data":"x","type":"url"}}"#),
            Some(REMOTE),
            "type after other keys"
        );
    }

    #[test]
    fn provider_side_tools_and_connectors_are_found_at_the_top_only() {
        assert_eq!(
            scan(r#"{"tools":[{"name":"Bash"},{"type":"web_fetch_20250910"}]}"#),
            Some(SERVER_TOOLS)
        );
        assert_eq!(
            scan(r#"{"mcp_servers":[{"url":"https://x"}]}"#),
            Some(CONNECTORS)
        );
        assert_eq!(scan(r#"{"container":"c"}"#), Some(CONNECTORS));
        // The same words inside a message are conversation, not a request.
        assert_eq!(
            scan(
                r#"{"messages":[{"content":[{"type":"tool_use","input":{"tools":[{"type":"x"}],"container":1}}]}]}"#
            ),
            None
        );
    }

    #[test]
    fn the_clis_own_tools_inline_sources_and_other_url_fields_pass() {
        assert_eq!(
            scan(
                r#"{"tools":[{"name":"Bash","input_schema":{"type":"object"}},{"type":"custom","name":"x"}]}"#
            ),
            None
        );
        assert_eq!(
            scan(
                r#"{"messages":[{"content":[{"type":"image","source":{"type":"base64","data":"AAAA"}}]}]}"#
            ),
            None
        );
        assert_eq!(
            scan(r#"{"type":"url","url":"https://x","text":"source"}"#),
            None,
            "a type outside a source"
        );
        assert_eq!(scan(r#"{"source":"url","n":[1,2.5,null,true]}"#), None);
    }

    #[test]
    fn a_body_that_is_not_json_or_nests_too_deep_is_an_error() {
        assert!(refusal(b"not json").is_err());
        assert!(refusal(br#"{"a":1} trailing"#).is_err());
        let deep = format!("{}{}", "[".repeat(500), "]".repeat(500));
        assert!(refusal(deep.as_bytes()).is_err());
    }
}
