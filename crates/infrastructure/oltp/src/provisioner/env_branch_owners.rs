//! Give each writer back, on an `empty` environment branch, the objects it
//! owns on production, or fail the landing naming the object and its owner.
//!
//! A `ReadWrite` writer is granted only `USAGE, CREATE` on its schema
//! (`schema::ensure_writer_sql`). It is meant to own the tables its migrations
//! created. On an `empty` branch it did not create them: production's
//! migration ledger is copied (`copy_meta_ledger`), so the build's migrations
//! are skipped, and the tables arrive through the provider's schema-only copy.
//! On Neon those copies appear to come out owned by another role (the branch
//! owner, or a Neon role). That is inferred from `permission denied for table
//! …` on every app query, not observed in a catalog. The writer can then
//! neither read its tables nor `ALTER` them in its next migration.
//!
//! **Production is the reference.** Not every object in an app's schema is
//! the writer's: the change stream's `SECURITY DEFINER` capture functions are
//! the owner's on purpose (`changes::install`), and so is a table a
//! workspace's `schemas/*.sql` made. So only what the writer owns on
//! production is handed back, with `ALTER … OWNER TO`. Ownership, not grants,
//! because a grant would let it read but its next `ALTER TABLE` would still be
//! refused. Not `REASSIGN OWNED BY`, which would move `oxy_meta` and every
//! other schema the old owner holds.
//!
//! This runs after the writers' grants are converged, because a new owner
//! needs `CREATE` on the schema. The branch owner is first granted the writer,
//! the same membership `roles::drop_role_plan`'s `admin_pre` gives it, so it
//! may hand objects over. An object whose owner the connection cannot act for
//! is skipped, and the check that follows names it. **A branch whose writer
//! does not own what it owns on production never reaches `migrating`.**
//! Nothing is written when nothing is mis-owned.

use std::collections::HashSet;

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tracing::info;

use crate::entity::roles::{self as oltp_roles, Entity as OltpRoles, GrantLevel};
use crate::entity::tenants as oltp_tenants;
use crate::env_branches::EnvBranchKey;
use crate::roles::quote_literal;
use crate::schema::{self, SchemaError, quote_ident, validate_name};

use super::branch_site::BranchSite;
use super::{OltpProvisioner, ProvisionerError};

/// How many mis-owned objects an error names before it says "and N more".
const NAMED: usize = 5;

/// One object in a writer's schema, as the catalog names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Object {
    /// `TABLE`, `SEQUENCE`, `ROUTINE`, `DOMAIN`, … — the `ALTER` keyword.
    pub(super) kind: String,
    /// Schema-qualified, quoted by the server, a routine with its identity
    /// arguments.
    pub(super) name: String,
    pub(super) owner: String,
    /// Takes its own `ALTER … OWNER`: false for a sequence a column owns,
    /// which follows its table.
    pub(super) direct: bool,
    /// The connection may act for the current owner.
    pub(super) actable: bool,
}

impl OltpProvisioner {
    /// Hand every `ReadWrite` writer back what it owns on production, then
    /// check that it does. See the module comment.
    pub(super) async fn restore_writer_ownership(
        &self,
        tenant: &oltp_tenants::Model,
        key: &EnvBranchKey,
        site: &BranchSite,
    ) -> Result<(), ProvisionerError> {
        let production = self.production_owner_dsn(tenant)?;
        let branch = self.branch_owner_dsn(tenant, site)?;
        // Membership goes where `drop_writer_on_site` grants it: the cluster
        // admin where roles are shared, the branch's owner where the branch
        // is its own cluster.
        let admin = match self.provider.role_admin_dsn() {
            Some(admin) if schema::shares_role_namespace(&tenant.provider) => admin,
            _ => branch.clone(),
        };
        for w in self.read_write_writers(tenant).await? {
            let theirs = self.owned_on_production(&production, &w).await?;
            let wrong = self.misowned(&branch, &w, &theirs).await?;
            if wrong.is_empty() {
                continue;
            }
            let grant = grant_writer_sql(&w.role_name, &site.owner_role)?;
            self.sql.execute_batch(&admin, &[grant]).await?;
            let fix = take_back_sql(&w.role_name, &wrong)?;
            self.sql.execute_batch(&branch, &fix).await?;
            let left = self.misowned(&branch, &w, &theirs).await?;
            if !left.is_empty() {
                return Err(not_owned(key, &w, &left));
            }
            info!(
                branch = %site.label,
                schema = %w.schema_name,
                objects = wrong.len(),
                "gave the writer back the objects it owns on production"
            );
        }
        Ok(())
    }

    async fn read_write_writers(
        &self,
        tenant: &oltp_tenants::Model,
    ) -> Result<Vec<oltp_roles::Model>, ProvisionerError> {
        Ok(OltpRoles::find()
            .filter(oltp_roles::Column::TenantRowId.eq(tenant.id))
            .filter(oltp_roles::Column::GrantLevel.eq(GrantLevel::ReadWrite))
            .all(&self.db)
            .await?)
    }

    /// `(kind, name)` of what the writer owns in its schema on production.
    async fn owned_on_production(
        &self,
        production: &str,
        w: &oltp_roles::Model,
    ) -> Result<HashSet<(String, String)>, ProvisionerError> {
        let sql = owned_sql(&w.schema_name, &w.role_name)?;
        let rows = self.sql.query_text_rows(production, &sql).await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let o = object_row(r);
                (o.kind, o.name)
            })
            .collect())
    }

    /// The objects in `theirs` that the writer does not own on the branch.
    async fn misowned(
        &self,
        branch: &str,
        w: &oltp_roles::Model,
        theirs: &HashSet<(String, String)>,
    ) -> Result<Vec<Object>, ProvisionerError> {
        if theirs.is_empty() {
            return Ok(Vec::new());
        }
        let sql = misowned_sql(&w.schema_name, &w.role_name)?;
        let rows = self.sql.query_text_rows(branch, &sql).await?;
        Ok(rows
            .into_iter()
            .map(object_row)
            .filter(|o| theirs.contains(&(o.kind.clone(), o.name.clone())))
            .collect())
    }
}

/// A row of [`owned_sql`] or [`misowned_sql`]; a missing column reads empty.
fn object_row(row: Vec<Option<String>>) -> Object {
    let mut cols = row.into_iter().map(Option::unwrap_or_default);
    let mut next = || cols.next().unwrap_or_default();
    Object {
        kind: next(),
        name: next(),
        owner: next(),
        direct: next() == "true",
        actable: next() == "true",
    }
}

fn not_owned(key: &EnvBranchKey, w: &oltp_roles::Model, left: &[Object]) -> ProvisionerError {
    ProvisionerError::EnvBranchObjectsNotOwned {
        org_id: key.org_id,
        env_name: key.env_name.clone(),
        schema: w.schema_name.clone(),
        writer: w.role_name.clone(),
        objects: describe(left),
    }
}

/// `table app_x.t (owned by r)`, the first [`NAMED`], then a count.
pub(super) fn describe(left: &[Object]) -> String {
    let mut named: Vec<String> = left
        .iter()
        .take(NAMED)
        .map(|o| {
            format!(
                "{} {} (owned by {})",
                o.kind.to_lowercase(),
                o.name,
                o.owner
            )
        })
        .collect();
    if left.len() > NAMED {
        named.push(format!("and {} more", left.len() - NAMED));
    }
    named.join(", ")
}

/// The branch owner may act for the writer. Idempotent: a member already is
/// told so in a notice.
pub(super) fn grant_writer_sql(writer: &str, owner: &str) -> Result<String, SchemaError> {
    validate_name(writer)?;
    validate_name(owner)?;
    Ok(format!(
        "GRANT {} TO {}",
        quote_ident(writer),
        quote_ident(owner)
    ))
}

/// `ALTER … OWNER TO writer` for each object that takes its own and whose
/// owner the connection can act for, in the order given (tables before
/// sequences). The rest are left for the check to name. `name` is the
/// server's own `format('%I…')`, so it is already quoted.
pub(super) fn take_back_sql(writer: &str, wrong: &[Object]) -> Result<Vec<String>, SchemaError> {
    validate_name(writer)?;
    let w = quote_ident(writer);
    Ok(wrong
        .iter()
        .filter(|o| o.direct && o.actable)
        .map(|o| format!("ALTER {} {} OWNER TO {w}", o.kind, o.name))
        .collect())
}

/// Every object in `schema` the step covers:
/// `(kind, name, owner oid, direct, pass)`.
///
/// - Relations: tables (partitions too), foreign tables, views, materialized
///   views, sequences. Indexes and TOAST tables follow their table.
/// - A sequence a column owns (`serial`, identity) follows its table's `ALTER
///   … OWNER` and refuses its own, so it is not `direct`; the check still
///   covers it. Sequences sort after the tables (`pass`).
/// - Routines (functions, procedures, aggregates), by identity arguments.
/// - Standalone types: enums, domains (`ALTER DOMAIN`), ranges, free-standing
///   composites. A table's row type and every array type follow their owner.
/// - Nothing an extension installed.
///
/// `search_path` is pinned first, so every name, a routine's argument types
/// included, renders schema-qualified the same way on production and on the
/// branch, whatever either session's default is.
fn objects_cte(schema: &str) -> String {
    let s = quote_literal(schema);
    format!(
        "SET search_path = pg_catalog, pg_temp; \
         WITH obj AS ( \
           SELECT CASE c.relkind WHEN 'f' THEN 'FOREIGN TABLE' WHEN 'v' THEN 'VIEW' \
                    WHEN 'm' THEN 'MATERIALIZED VIEW' WHEN 'S' THEN 'SEQUENCE' \
                    ELSE 'TABLE' END AS kind, \
                  format('%I.%I', n.nspname, c.relname) AS name, c.relowner AS owner, \
                  NOT EXISTS (SELECT 1 FROM pg_depend d \
                    WHERE c.relkind = 'S' AND d.classid = 'pg_class'::regclass \
                      AND d.objid = c.oid AND d.refclassid = 'pg_class'::regclass \
                      AND d.deptype IN ('a', 'i')) AS direct, \
                  CASE WHEN c.relkind = 'S' THEN 1 ELSE 0 END AS pass \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
            WHERE n.nspname = {s} AND c.relkind IN ('r', 'p', 'f', 'v', 'm', 'S') \
              AND NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.classid = 'pg_class'::regclass \
                AND e.objid = c.oid AND e.deptype = 'e') \
           UNION ALL \
           SELECT 'ROUTINE', format('%I.%I(%s)', n.nspname, p.proname, \
                    pg_get_function_identity_arguments(p.oid)), p.proowner, true, 0 \
             FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
            WHERE n.nspname = {s} \
              AND NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.classid = 'pg_proc'::regclass \
                AND e.objid = p.oid AND e.deptype = 'e') \
           UNION ALL \
           SELECT CASE t.typtype WHEN 'd' THEN 'DOMAIN' ELSE 'TYPE' END, \
                  format('%I.%I', n.nspname, t.typname), t.typowner, true, 0 \
             FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
            WHERE n.nspname = {s} AND t.typtype IN ('c', 'd', 'e', 'r') \
              AND (t.typrelid = 0 \
                OR (SELECT r.relkind FROM pg_class r WHERE r.oid = t.typrelid) = 'c') \
              AND NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.classid = 'pg_type'::regclass \
                AND e.objid = t.oid AND e.deptype = 'e') \
         ) "
    )
}

/// The writer's role oid, or `NULL` where it does not exist.
fn writer_oid(writer: &str) -> String {
    format!(
        "(SELECT oid FROM pg_roles WHERE rolname = {})",
        quote_literal(writer)
    )
}

/// `(kind, name)` of every object in `schema` that `writer` owns.
pub(super) fn owned_sql(schema: &str, writer: &str) -> Result<String, SchemaError> {
    validate_name(schema)?;
    validate_name(writer)?;
    Ok(format!(
        "{cte}SELECT kind, name FROM obj WHERE owner = {w}",
        cte = objects_cte(schema),
        w = writer_oid(writer),
    ))
}

/// [`Object`] rows for every object in `schema` that `writer` does not own,
/// tables before sequences.
pub(super) fn misowned_sql(schema: &str, writer: &str) -> Result<String, SchemaError> {
    validate_name(schema)?;
    validate_name(writer)?;
    Ok(format!(
        "{cte}SELECT kind, name, pg_get_userbyid(owner)::text, direct::text, \
                pg_has_role(owner, 'USAGE')::text \
           FROM obj WHERE owner IS DISTINCT FROM {w} ORDER BY pass, kind, name",
        cte = objects_cte(schema),
        w = writer_oid(writer),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(kind: &str, name: &str, owner: &str) -> Object {
        Object {
            kind: kind.into(),
            name: name.into(),
            owner: owner.into(),
            direct: true,
            actable: true,
        }
    }

    #[test]
    fn the_error_names_each_object_and_its_owner() {
        let left = [
            o("TABLE", "app_kept.settings_docs", "neondb_owner"),
            o("ROUTINE", "app_kept.f(a integer)", "cloud_admin"),
        ];
        assert_eq!(
            describe(&left),
            "table app_kept.settings_docs (owned by neondb_owner), \
             routine app_kept.f(a integer) (owned by cloud_admin)"
        );
    }

    #[test]
    fn a_long_list_is_cut_with_a_count() {
        let left: Vec<_> = (0..8)
            .map(|i| o("TABLE", &format!("s.t{i}"), "x"))
            .collect();
        let text = describe(&left);
        assert!(text.ends_with("s.t4 (owned by x), and 3 more"), "{text}");
    }

    #[test]
    fn a_row_reads_its_flags_and_a_short_one_reads_empty() {
        let row = |v: &[&str]| v.iter().map(|s| Some(s.to_string())).collect();
        let full = object_row(row(&["SEQUENCE", "s.q", "r", "false", "true"]));
        assert!(!full.direct && full.actable, "{full:?}");
        let short = object_row(row(&["TABLE"]));
        assert_eq!((short.name.as_str(), short.direct), ("", false));
    }

    #[test]
    fn the_take_back_skips_what_follows_its_table_and_what_it_cannot_act_for() {
        let mut linked = o("SEQUENCE", "s.t_id_seq", "owner");
        linked.direct = false;
        let mut foreign = o("TABLE", "s.theirs", "cloud_admin");
        foreign.actable = false;
        let wrong = [
            o("TABLE", "s.t", "owner"),
            linked,
            foreign,
            o("ROUTINE", "s.f()", "owner"),
        ];
        assert_eq!(
            take_back_sql("app_s_rw", &wrong).unwrap(),
            [
                "ALTER TABLE s.t OWNER TO \"app_s_rw\"",
                "ALTER ROUTINE s.f() OWNER TO \"app_s_rw\"",
            ]
        );
    }

    #[test]
    fn the_reads_cover_one_schema_and_one_writer() {
        for sql in [
            owned_sql("app_kept", "app_kept_rw").unwrap(),
            misowned_sql("app_kept", "app_kept_rw").unwrap(),
        ] {
            assert!(sql.starts_with("SET search_path = pg_catalog"), "{sql}");
            assert!(sql.contains("n.nspname = 'app_kept'"), "{sql}");
            assert!(sql.contains("rolname = 'app_kept_rw'"), "{sql}");
            assert!(
                sql.contains("e.deptype = 'e'"),
                "extensions are left: {sql}"
            );
        }
    }

    #[test]
    fn a_name_that_fails_the_rule_is_refused() {
        assert!(misowned_sql("app'x", "w").is_err());
        assert!(owned_sql("s", "w; drop").is_err());
        assert!(take_back_sql("w\"", &[]).is_err());
        assert!(grant_writer_sql("w", "o\"").is_err());
        assert_eq!(
            grant_writer_sql("app_kept_rw", "neondb_owner").unwrap(),
            "GRANT \"app_kept_rw\" TO \"neondb_owner\""
        );
    }
}
