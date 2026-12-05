//! A custom-app sandbox's own schema name inside the org's **staging branch**
//! database: `app_<writer>__<label>` (`internal-docs/per-org-oltp-postgres.md`
//! → Sandbox schemas on the staging branch).
//!
//! **The name is derived, never taken.** [`SandboxSchema`] can only be built
//! from an app writer and an environment label, so nothing creates, connects
//! to or drops a schema a caller spelled. Pure: the owner's DDL and the seed
//! are the store client's (`oxy_oltp::sandbox_schema`).

use super::WriterRef;

/// Between an app's schema and the environment its copy belongs to. A writer
/// name maps each hyphen of a slug to one underscore, and no slug holds `--`,
/// so nothing else produces a double underscore — the separator the Airhouse
/// sibling uses, for the same reason (`airhouse::app_schema`).
pub const SEPARATOR: &str = "__";

/// Postgres's identifier limit. A longer name is refused, never truncated: a
/// truncated name could meet another schema.
pub const MAX_SCHEMA_LEN: usize = 63;

/// Why [`SandboxSchema::for_writer`] refused a name.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SandboxNameError {
    #[error("{0} is not a custom app's writer; only an app has sandbox schemas")]
    NotAnApp(String),
    /// A legacy slug holding `--` derives a schema that already holds the
    /// separator, so a copy of it could not be told from another app's.
    #[error(
        "the app's own schema {0} holds `__` (a legacy slug with `--`), so it has no sandbox \
         schemas"
    )]
    LegacyAppSchema(String),
    #[error("{0:?} is not an environment's schema label")]
    BadLabel(String),
    #[error(
        "the sandbox's OLTP schema {name} would be {len} bytes, over Postgres's {MAX_SCHEMA_LEN}; \
         use a shorter sandbox handle (it is never truncated)"
    )]
    TooLong { name: String, len: usize },
}

/// One sandbox's schema on the staging branch: `app_<writer>__<label>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxSchema {
    /// The app's own schema — staging's copy on the branch, which a new
    /// sandbox schema is seeded from.
    app_schema: String,
    name: String,
}

impl SandboxSchema {
    /// The schema of `writer`'s sandbox whose label is `label`
    /// (`AppEnvironment::schema_label`: `dev_<handle>`, each `-` as `_`).
    ///
    /// Refused — and the caller refuses the sandbox's OLTP rather than guess a
    /// home — for a pipeline's writer, an app schema that already holds the
    /// separator, a label that is not one, and a name over [`MAX_SCHEMA_LEN`].
    pub fn for_writer(writer: &WriterRef, label: &str) -> Result<Self, SandboxNameError> {
        let WriterRef::App(_) = writer else {
            return Err(SandboxNameError::NotAnApp(writer.to_string()));
        };
        let app_schema = writer.schema_name();
        if app_schema.contains(SEPARATOR) {
            return Err(SandboxNameError::LegacyAppSchema(app_schema));
        }
        if !is_schema_label(label) {
            return Err(SandboxNameError::BadLabel(label.to_string()));
        }
        let name = format!("{app_schema}{SEPARATOR}{label}");
        if name.len() > MAX_SCHEMA_LEN {
            return Err(SandboxNameError::TooLong {
                len: name.len(),
                name,
            });
        }
        Ok(Self { app_schema, name })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Staging's schema on the branch, which this one is a copy of.
    pub fn app_schema(&self) -> &str {
        &self.app_schema
    }
}

impl std::fmt::Display for SandboxSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// `[a-z][a-z0-9]*(_[a-z0-9]+)*`: lowercase letters, digits and single inner
/// underscores, starting with a letter — so a label never holds the separator.
fn is_schema_label(label: &str) -> bool {
    label.starts_with(|c: char| c.is_ascii_lowercase())
        && !label.ends_with('_')
        && !label.contains(SEPARATOR)
        && label
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> WriterRef {
        WriterRef::app(name).expect("a writer")
    }

    #[test]
    fn the_name_is_the_app_schema_and_the_sandbox_label() {
        let schema = SandboxSchema::for_writer(&app("store_ops"), "dev_a1").expect("a name");
        assert_eq!(schema.name(), "app_store_ops__dev_a1");
        assert_eq!(schema.app_schema(), "app_store_ops");
        assert_eq!(schema.to_string(), "app_store_ops__dev_a1");
    }

    /// Two sandboxes of one app, and one handle under two apps, never share a
    /// name: neither a writer nor a label holds the separator, so the first
    /// `__` splits a name one way only.
    #[test]
    fn distinct_apps_and_sandboxes_get_distinct_names() {
        let names: std::collections::HashSet<String> = [
            ("store", "dev_a1"),
            ("store", "dev_a_1"),
            ("store_dev", "dev_a1"),
            ("store", "dev_a1_b"),
            ("store_a1", "dev_b"),
        ]
        .iter()
        .map(|(writer, label)| {
            SandboxSchema::for_writer(&app(writer), label)
                .expect("a name")
                .name()
                .to_string()
        })
        .collect();
        assert_eq!(names.len(), 5);
    }

    /// A legacy slug holding `--` derives a writer that holds the separator:
    /// its own schema reads as another app's sandbox, so it gets none.
    #[test]
    fn an_app_schema_holding_the_separator_has_no_sandbox_schema() {
        let err = SandboxSchema::for_writer(&app("store__dev_a1"), "dev_b").unwrap_err();
        assert!(
            matches!(&err, SandboxNameError::LegacyAppSchema(s) if s == "app_store__dev_a1"),
            "{err}"
        );
    }

    #[test]
    fn only_an_app_has_sandbox_schemas() {
        let pipeline = WriterRef::pipeline("toast").expect("a writer");
        let err = SandboxSchema::for_writer(&pipeline, "dev_a1").unwrap_err();
        assert!(matches!(err, SandboxNameError::NotAnApp(_)), "{err}");
    }

    #[test]
    fn a_label_that_could_hold_a_second_separator_or_needs_quoting_is_refused() {
        for label in [
            "", "dev-a1", "Dev_a1", "_dev", "dev_", "dev__a1", "1dev", "a b",
        ] {
            let err = SandboxSchema::for_writer(&app("store"), label).unwrap_err();
            assert!(
                matches!(err, SandboxNameError::BadLabel(_)),
                "{label:?}: {err}"
            );
        }
    }

    /// 63 bytes is the longest name; one more is refused, never cut — the
    /// same bound the Airhouse sibling has (a 41-character writer with a
    /// 12-character handle).
    #[test]
    fn a_name_over_the_identifier_limit_is_refused_not_truncated() {
        let label = "dev_abcdefghijkl";
        assert_eq!(label.len(), 16);
        let fits = "a".repeat(MAX_SCHEMA_LEN - "app_".len() - SEPARATOR.len() - label.len());
        assert_eq!(fits.len(), 41);
        let schema = SandboxSchema::for_writer(&app(&fits), label).expect("63 bytes fits");
        assert_eq!(schema.name().len(), MAX_SCHEMA_LEN);

        let over = "a".repeat(fits.len() + 1);
        let err = SandboxSchema::for_writer(&app(&over), label).unwrap_err();
        assert!(
            matches!(&err, SandboxNameError::TooLong { len: 64, .. }),
            "{err}"
        );
        assert!(err.to_string().contains("never truncated"), "{err}");
    }
}
