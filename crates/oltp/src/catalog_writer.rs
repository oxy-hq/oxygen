//! The OLTP writer a catalog app's installs own (`internal-docs/catalog-apps.md`
//! §2.1), beside the one an app derives from its own slug
//! ([`crate::schema::app_writer_name`]).

use uuid::Uuid;

use crate::schema::validate_name;

/// What [`catalog_writer_name`] puts before a catalog app's id.
pub const CATALOG_WRITER_PREFIX: &str = "cat__";

/// The OLTP writer every install of the catalog app `catalog_app_id` owns in
/// its org: `cat__` and the app's id, so schema `app_cat__<32 hex>`, the same
/// in every org that installs it.
///
/// Named after the catalog app's id, not a slug: unique across publishers and
/// fixed for the app's life, so neither another catalog app nor a rename can
/// point an install at someone else's tables, and renaming an install keeps its
/// data. No app's own writer takes the name: [`crate::schema::app_writer_name`]
/// derives nothing from a slug starting `cat--`, the only slug that could
/// derive a `cat__` name.
pub fn catalog_writer_name(catalog_app_id: Uuid) -> String {
    let name = format!("{CATALOG_WRITER_PREFIX}{}", catalog_app_id.simple());
    debug_assert!(
        validate_name(&name).is_ok(),
        "{name} is a valid writer name"
    );
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{WriterRef, app_writer_name};

    #[test]
    fn a_catalog_writer_is_named_after_the_catalog_app_and_no_app_can_take_it() {
        let id = Uuid::parse_str("5f1d2c3b-4a59-4687-9a1b-2c3d4e5f6a7b").unwrap();
        let name = catalog_writer_name(id);
        assert_eq!(name, "cat__5f1d2c3b4a5946879a1b2c3d4e5f6a7b");
        let w = WriterRef::app(&name).expect("a valid writer");
        assert_eq!(w.schema_name(), "app_cat__5f1d2c3b4a5946879a1b2c3d4e5f6a7b");
        // The one slug that would derive it derives nothing.
        assert_eq!(
            app_writer_name("cat--5f1d2c3b4a5946879a1b2c3d4e5f6a7b"),
            None
        );
        assert_eq!(app_writer_name("cat-hr").as_deref(), Some("cat_hr"));
    }
}
