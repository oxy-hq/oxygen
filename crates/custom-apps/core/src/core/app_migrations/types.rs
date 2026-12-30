//! The vocabulary: what can go wrong, what was declared, what was applied.

/// `custom_app_migrations.store` for a file applied to the app's OLTP schema —
/// `oxy_oltp`'s own constant, since a branch cut copies and clears these rows.
pub const STORE_OLTP: &str = oxy_shared::oltp_writer::LEDGER_STORE_OLTP;
/// `custom_app_migrations.store` for a file applied to the app's Airhouse schema.
pub const STORE_AIRHOUSE: &str = "airhouse";

/// Which database of a store a migration is applied to — the
/// `custom_app_migrations.target` column, part of the ledger key.
///
/// Every apply today targets production. The other two are the design's
/// non-production targets (`internal-docs/2026-09-10-custom-app-environments-
/// design.md` §4.3): an OLTP branch and an Airhouse schema. They exist here so
/// the ledger is keyed by target before anything applies to one — a staging
/// apply recorded without its target would read as applied to production, and
/// the next promote would skip production's DDL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationTarget {
    Production,
    /// A non-production OLTP branch, by its provider branch id.
    Branch(String),
    /// A non-production Airhouse schema, by name.
    Schema(String),
    /// A catalog install's store in this org, recorded under the catalog
    /// app: the store is the org's and the app's, so it outlives any one
    /// install row (`super::install`).
    Install(uuid::Uuid),
}

impl MigrationTarget {
    /// The `custom_app_migrations.target` value.
    pub fn as_key(&self) -> String {
        match self {
            Self::Production => oxy_shared::oltp_writer::LEDGER_PRODUCTION.to_string(),
            Self::Branch(id) => oxy_shared::oltp_writer::ledger_target(id),
            Self::Schema(name) => format!("schema:{name}"),
            Self::Install(org_id) => format!("install:{org_id}"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error("{0}")]
    BadManifest(String),
    #[error(
        "the `migrations.dir` {0:?} in oxy-app.json is not a safe path inside the bundle — \
         use a plain relative directory such as \"migrations\""
    )]
    UnsafeDir(String),
    /// Declaring a directory the bundle does not populate is almost always a
    /// typo or a build that forgot to copy the files. Shipping the app anyway
    /// would land as `relation does not exist` on a user, so it is refused.
    #[error(
        "oxy-app.json declares migrations in {dir:?} but the bundle carries no `.sql` files \
         there — check the directory name and that your build copies it into the bundle"
    )]
    EmptyDir { dir: String },
    #[error("migration {filename:?} is not valid UTF-8 text: {message}")]
    NotUtf8 { filename: String, message: String },
    /// THE rule. See the module docs.
    #[error(
        "migration {filename:?} was already applied to this app with different contents \
         (recorded {applied}, bundle has {bundled}). Editing a migration that has already run \
         diverges this app's database from what the file says — add a NEW migration file \
         instead."
    )]
    ChecksumMismatch {
        filename: String,
        applied: String,
        bundled: String,
    },
    /// The same rule reached by the other route: an author who renames an
    /// applied file gets a new ledger key and would re-run it. That is precisely
    /// how the launcher-plan row got duplicated, so it is refused by content.
    #[error(
        "migration {filename:?} has the same contents as {applied_as:?}, which this app has \
         already applied — renaming or copying an applied migration would run it a second time. \
         Restore the original name, or write a new migration that makes the change you want."
    )]
    AlreadyAppliedUnderAnotherName {
        filename: String,
        applied_as: String,
    },
    #[error(
        "this app declares schema migrations but its OLTP schema could not be resolved: {0}. \
         Ask whoever operates this org to provision the app's OLTP store."
    )]
    NoSchema(String),
    #[error("could not connect to the app's OLTP database: {0}")]
    Connect(String),
    #[error(
        "another promote is applying this app's migrations — wait for it to finish and \
         re-publish"
    )]
    Busy,
    #[error("migration {filename:?} failed: {message}")]
    Failed { filename: String, message: String },
    /// A statement waited its `lock_timeout` for a table the live app was
    /// using and gave up. Not [`MigrationError::Failed`]: the SQL is not
    /// wrong, nothing in the file was applied, and the same promote retried
    /// when the table is quieter applies it.
    #[error(
        "migration {filename:?} gave up waiting for a lock on a table in use ({message}); \
         nothing in it was applied — retry when the table is quieter"
    )]
    LockTimeout { filename: String, message: String },
    /// An Airhouse migration breaks a rule checked before anything runs: an
    /// object outside the app's schema, or a key, `UNIQUE`, index or foreign key
    /// DuckLake cannot hold.
    #[error("Airhouse migration {filename:?} was refused: {message}")]
    AirhouseRule { filename: String, message: String },
    /// The tenant connection or transaction machinery failed around a file —
    /// beginning a transaction, or committing one.
    ///
    /// Split from [`MigrationError::Failed`] because the two are opposite
    /// answers to "whose problem is this". `Failed` is the file's SQL being
    /// wrong: the author fixes it and re-publishes, and a retry without a change
    /// is pointless. This one is ours — a dropped connection, a tenant restart —
    /// and a retry is exactly the right response. Reporting it as author fault
    /// told CI "your change is wrong" about a blip, and reporting the reverse
    /// makes a permanently broken migration look like a flake worth retrying
    /// forever.
    #[error("the app store was unreachable while applying {filename}: {message}")]
    Infra { filename: String, message: String },
    #[error(
        "migration {filename:?} applied but could not be recorded in the ledger ({message}); \
         re-publishing will attempt it again, which will fail loudly rather than run it twice"
    )]
    LedgerWriteFailed { filename: String, message: String },
    #[error("database error: {0}")]
    Db(String),
}

impl MigrationError {
    /// Whether the publisher can fix this by changing the bundle.
    ///
    /// Drives the HTTP status: a 4xx tells CI "your change is wrong", a 5xx
    /// tells it "retry". Getting this backwards makes a permanently broken
    /// migration look like a flake worth retrying forever.
    pub fn is_author_fault(&self) -> bool {
        matches!(
            self,
            MigrationError::BadManifest(_)
                | MigrationError::UnsafeDir(_)
                | MigrationError::EmptyDir { .. }
                | MigrationError::NotUtf8 { .. }
                | MigrationError::ChecksumMismatch { .. }
                | MigrationError::AlreadyAppliedUnderAnotherName { .. }
                // `NoSchema` stays author fault: it is reached only when the
                // app's own SLUG cannot back a schema name, which is a bundle
                // fact the publisher controls. The store being unprovisioned is
                // `Infra`, deliberately absent from this list.
                | MigrationError::NoSchema(_)
                | MigrationError::Failed { .. }
                | MigrationError::AirhouseRule { .. }
        )
    }

    /// Whether re-running the same publish could succeed.
    ///
    /// `Infra` joins `Busy` here: a dropped connection or an unreachable store
    /// is transient by nature, and the same bundle republished after it clears
    /// will apply exactly the files it was going to apply. `LockTimeout` is the
    /// same: the file is right, the table was busy.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            MigrationError::Busy
                | MigrationError::Infra { .. }
                | MigrationError::LockTimeout { .. }
        )
    }
}

/// One `.sql` file the bundle declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredMigration {
    /// Path RELATIVE to the declared directory — the ledger key. Relative so
    /// renaming the directory in `oxy-app.json` does not orphan the ledger and
    /// re-run every file against tables that already exist.
    pub filename: String,
    /// Lowercase hex SHA-256 of the bytes as shipped.
    pub checksum: String,
    pub sql: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub applied: Vec<String>,
    pub already_applied: usize,
    /// Files not started because the apply's deadline passed between files;
    /// the next apply plans them again.
    pub deferred: Vec<String>,
}

impl Applied {
    /// One line for the publish log. Empty when the app declares nothing, so a
    /// caller can log it unconditionally.
    pub fn summary(&self) -> String {
        if self.applied.is_empty() && self.already_applied == 0 && self.deferred.is_empty() {
            return String::new();
        }
        let summary = format!(
            "{} schema migration(s) applied, {} already present",
            self.applied.len(),
            self.already_applied
        );
        match self.deferred.len() {
            0 => summary,
            n => format!("{summary}, {n} deferred to the next publish"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MigrationTarget;

    /// A branch's ledger rows are written here and cleared by `oxy-oltp` when
    /// the branch is reset or deleted — two crates spelling one key. If they
    /// drift, a reset leaves staging's applied files in place and the fresh
    /// copy is never migrated.
    #[test]
    fn a_branch_target_is_the_key_oltp_clears() {
        assert_eq!(
            MigrationTarget::Branch("br-cold-sky".into()).as_key(),
            oxy_shared::oltp_writer::ledger_target("br-cold-sky"),
        );
        assert_eq!(
            MigrationTarget::Branch("br-cold-sky".into()).as_key(),
            "branch:br-cold-sky"
        );
        // The keys a branch cut copies from production's rows.
        assert_eq!(MigrationTarget::Production.as_key(), "production");
        assert_eq!(super::STORE_OLTP, "oltp");
    }
}
