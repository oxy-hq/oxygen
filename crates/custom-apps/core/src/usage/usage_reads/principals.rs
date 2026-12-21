//! The platform's service principals, which no usage read counts.
//!
//! A service token (`oxysvc_`, `oxy_authn::token::service`) authenticates as
//! the principal `service:<name>`, backed by a `users` row of that name with no
//! email. The external monitor is one: it loads the apps it watches every few
//! minutes, and while the serve path wrote a view for it, it was most of an
//! app's "views" and one of its "people" (Store Ops, 1-16 Dec 2026: 2,116 of
//! 2,297 views). The serve path writes no view for a service principal now;
//! these reads leave out the rows written before that, in either store.
//!
//! One rule, written once ([`service_users!`]), for both stores: Postgres runs
//! it as a subquery ([`not_service!`]); Airhouse cannot reach `users`, so an
//! Airhouse read is handed the ids it names ([`service_user_ids`]) as literals
//! ([`without_services`]).
//!
//! An enrolled frontline worker is never a service principal, whatever a
//! manager typed as their name: a crew member's `users` row also has no email,
//! and the rule must not be able to drop a person from Activity.

use oxy_shared::ducklake_sql::sql_str;
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};
use uuid::Uuid;

/// The rule, as a Postgres query of the ids of every service principal's
/// `users` row. A literal, so a `const` query can embed it with `concat!`.
macro_rules! service_users {
    () => {
        "SELECT u.id FROM users u \
         WHERE u.email IS NULL AND u.name LIKE 'service:%' \
           AND NOT EXISTS (SELECT 1 FROM org_frontline_members f WHERE f.user_id = u.id)"
    };
}

/// A Postgres condition: `$column` (a user id) is not a service principal. A
/// string literal, so a `const` query embeds it with `concat!`.
macro_rules! not_service {
    ($column:literal) => {
        concat!(
            $column,
            " NOT IN (",
            $crate::usage::usage_reads::principals::service_users!(),
            ")"
        )
    };
}

pub(super) use {not_service, service_users};

/// The ids of every service principal's `users` row, for a read whose store
/// cannot run the rule itself (Airhouse).
pub(super) async fn service_user_ids(db: &DatabaseConnection) -> Result<Vec<Uuid>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        id: Uuid,
    }
    let rows = Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        service_users!(),
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.id).collect())
}

/// An Airhouse condition, to append to a `WHERE`: the row's `user_id` is none
/// of `services`. Empty when there are none (`NOT IN ()` is not SQL).
pub(super) fn without_services(services: &[Uuid]) -> String {
    if services.is_empty() {
        return String::new();
    }
    let list = services
        .iter()
        .map(|id| sql_str(&id.to_string()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(" AND user_id NOT IN ({list})")
}

#[cfg(test)]
#[path = "principals_tests.rs"]
mod tests;
