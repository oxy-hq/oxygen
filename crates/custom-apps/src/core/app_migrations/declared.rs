//! What one stored build declares, per store, and what a rollback's target
//! lacks. Reading a build's declarations out of the manifest and the build
//! store is `crate::declared_migrations`'s: this module names neither.

use super::types::DeclaredMigration;

/// What one stored build declares, per store.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StoredMigrations {
    pub oltp: Vec<DeclaredMigration>,
    pub airhouse: Vec<DeclaredMigration>,
}

impl StoredMigrations {
    /// The file names per store, `(oltp, airhouse)`.
    pub fn filenames(&self) -> (Vec<String>, Vec<String>) {
        let names = |m: &[DeclaredMigration]| m.iter().map(|f| f.filename.clone()).collect();
        (names(&self.oltp), names(&self.airhouse))
    }
}

/// How many of `current`'s files `target` does not carry — what a rollback
/// warns about ("the target predates N applied migrations"). Never reversed:
/// the tables stay.
pub fn files_not_in(current: &StoredMigrations, target: &StoredMigrations) -> usize {
    let missing = |a: &[DeclaredMigration], b: &[DeclaredMigration]| {
        a.iter()
            .filter(|f| !b.iter().any(|g| g.filename == f.filename))
            .count()
    };
    missing(&current.oltp, &target.oltp) + missing(&current.airhouse, &target.airhouse)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> DeclaredMigration {
        DeclaredMigration {
            filename: name.to_string(),
            checksum: format!("sum-{name}"),
            sql: String::new(),
        }
    }

    #[test]
    fn a_rollback_counts_the_files_its_target_does_not_carry() {
        let current = StoredMigrations {
            oltp: vec![file("0001.sql"), file("0002.sql")],
            airhouse: vec![file("0001_visits.sql")],
        };
        let target = StoredMigrations {
            oltp: vec![file("0001.sql")],
            airhouse: Vec::new(),
        };
        assert_eq!(files_not_in(&current, &target), 2);
        assert_eq!(files_not_in(&target, &current), 0);
    }
}
