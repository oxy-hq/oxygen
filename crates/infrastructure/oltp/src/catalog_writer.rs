//! The OLTP writer a catalog app's installs own (`internal-docs/catalog-apps.md`
//! §2.1), beside the one an app derives from its own slug
//! ([`crate::schema::app_writer_name`]).

// The catalog writer's name is the kernel's since domain CA4.
pub use oxy_shared::oltp_writer::{CATALOG_WRITER_PREFIX, catalog_writer_name};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{WriterRef, app_writer_name};
    use uuid::Uuid;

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
