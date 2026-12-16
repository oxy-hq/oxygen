//! A preview schema's first create, with no control-plane transaction open
//! while Airhouse runs it (gap G1, `internal-docs/postgres-session-limits.md`).
//!
//! It used to lock the registry row (`FOR UPDATE`) and hold that transaction
//! across `CREATE SCHEMA`, so nothing bounded the hold, and a session timeout
//! could not be added: one that cut the transaction after Airhouse created the
//! schema, but before the row recorded it, left a schema the next write found
//! already there and refused as someone else's.
//!
//! Now each step is one autocommit statement on the row, and Airhouse is
//! called between them:
//!
//! 1. **Probe, then claim.** An unclaimed row asks Airhouse whether the
//!    schema is there. If it is, it was there before any claim: someone
//!    else's, so the row is refused. If not, `schema_claimed_at` is set.
//! 2. **Create under the claim.** A strict `CREATE SCHEMA`. It succeeding, or
//!    finding the schema already there, both mean the schema is the claim's
//!    (made just now, or by a claimant that was cut off or raced this one), so
//!    `schema_created_at` is recorded either way.
//!
//! **Why two creators cannot both win wrongly.** The claim and the refusal are
//! each one `UPDATE` conditional on the row being unclaimed, uncreated and
//! unrefused, so Postgres lets exactly one of them land; the loser re-reads and
//! follows the row. A refusal needs a probe that saw the schema and an
//! unclaimed row after it, and a claim needs a probe that did not see it; a
//! creator only creates once the row is claimed, so a refusal can never land
//! on a schema a claimant created. Two claimants may both send `CREATE
//! SCHEMA`: one makes it, the other finds it there and adopts it, and both
//! record the same `schema_created_at`.
//!
//! **Why a creator cut off anywhere leaves state the next caller completes.**
//! Cut before the claim: the row is unclaimed and the schema absent, as
//! before. Cut after the claim, before or after `CREATE SCHEMA` (a lost
//! response included): the row is claimed and uncreated, and the next caller
//! creates the schema, or finds it and adopts it. Cut after recording: done.
//! When no caller comes back, the TTL drop treats a claimed row like a created
//! one and drops what the preview recorded there (`oxy_api_previews::drop`).
//!
//! **What is left.** A schema someone else makes by hand between a creator's
//! probe and its create is taken as the claim's. The drop still drops only
//! the relations the preview recorded and refuses a schema holding anything
//! else, so it never takes theirs.
//!
//! **The claim belongs to one incarnation of the row.** A claim is held while
//! it is no older than `created_at`; re-arming a row after a drop resets
//! `created_at` (and, here, the claim), so a claim left from before the drop
//! never vouches for a schema someone made after it.

use oxy_sql_rules::preview_sql::Refused;
use sea_orm::{DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use super::{RegistryError, exec, refusal};
use crate::ddl::{PreviewDdlError, SchemaCreator, not_the_previews};

/// The claim predicate, the same in every statement here and in the drop's.
macro_rules! claim_held {
    () => {
        "(schema_claimed_at IS NOT NULL AND schema_claimed_at >= created_at)"
    };
}

/// [`claim_held!`] for SQL built elsewhere: the TTL drop counts a row whose
/// create is claimed as created, and closes a row it found uncreated only
/// while no claim is held.
pub const CLAIM_HELD: &str = claim_held!();

/// The live row, read without a lock.
const READ_SQL: &str = concat!(
    "SELECT (schema_created_at IS NOT NULL) AS created, (refused_at IS NOT NULL) AS refused, ",
    claim_held!(),
    " AS claimed FROM workspace_preview_schemas \
     WHERE workspace_id = $1 AND schema_name = $2 AND dropped_at IS NULL"
);

/// Claim the first create: only an unclaimed, uncreated, unrefused live row.
const CLAIM_SQL: &str = concat!(
    "UPDATE workspace_preview_schemas SET schema_claimed_at = now() \
     WHERE workspace_id = $1 AND schema_name = $2 AND dropped_at IS NULL \
       AND refused_at IS NULL AND schema_created_at IS NULL AND NOT ",
    claim_held!()
);

/// Refuse a row whose schema was there before any claim: the same condition as
/// [`CLAIM_SQL`], so a claim and a refusal never both land.
const REFUSE_UNCLAIMED_SQL: &str = concat!(
    "UPDATE workspace_preview_schemas \
     SET refused_at = now(), refused_reason = $3, drop_run_id = NULL, drop_claimed_at = NULL \
     WHERE workspace_id = $1 AND schema_name = $2 AND dropped_at IS NULL \
       AND refused_at IS NULL AND schema_created_at IS NULL AND NOT ",
    claim_held!()
);

/// Record the create. Idempotent: a second claimant keeps the first's time.
const RECORD_SQL: &str = "\
    UPDATE workspace_preview_schemas \
    SET schema_created_at = COALESCE(schema_created_at, now()) \
    WHERE workspace_id = $1 AND schema_name = $2 AND dropped_at IS NULL AND refused_at IS NULL";

/// Steps a create can take: probe, claim or refuse, create, record, plus a
/// re-read after each conditional write another caller beat.
const MAX_READS: usize = 4;

/// What the registry row says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowState {
    /// No live row: dropped while this write was creating it.
    Gone,
    Created,
    Refused,
    /// A creator claimed the create and has not recorded it.
    Claimed,
    Unclaimed,
}

/// What to do about a row in that state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Done,
    Refuse,
    /// Fail the write; a retry re-arms the row.
    Retry,
    /// Ask Airhouse whether the schema is there before claiming it.
    Probe,
    /// Send `CREATE SCHEMA` under the claim.
    Create,
}

pub(super) fn step_for(state: RowState) -> Step {
    match state {
        RowState::Gone => Step::Retry,
        RowState::Created => Step::Done,
        RowState::Refused => Step::Refuse,
        RowState::Unclaimed => Step::Probe,
        RowState::Claimed => Step::Create,
    }
}

/// What an unclaimed row's probe decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Probed {
    /// The schema is absent: claim it.
    Claim,
    /// The schema was there before any claim: someone else's.
    NotOurs,
}

pub(super) fn after_probe(present: bool) -> Probed {
    if present {
        Probed::NotOurs
    } else {
        Probed::Claim
    }
}

/// What a create under a claim found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Created {
    /// This call made the schema.
    Made,
    /// The schema was there: the claim's, made by a claimant that was cut off
    /// or raced this one. Adopted, never refused.
    Adopted,
}

pub(super) fn after_create(
    result: Result<(), PreviewDdlError>,
) -> Result<Created, PreviewDdlError> {
    match result {
        Ok(()) => Ok(Created::Made),
        Err(PreviewDdlError::AlreadyExists(_)) => Ok(Created::Adopted),
        Err(other) => Err(other),
    }
}

/// Bring an armed, uncreated row to created (or refused), one short statement
/// at a time, with Airhouse called between them.
pub(super) async fn create_claimed(
    db: &DatabaseConnection,
    ddl: &dyn SchemaCreator,
    workspace_id: Uuid,
    schema: &str,
) -> Result<(), RegistryError> {
    for _ in 0..MAX_READS {
        let done = match step_for(read(db, workspace_id, schema).await?) {
            Step::Done => true,
            Step::Retry => return Err(gone(schema)),
            Step::Refuse => return Err(Refused(refusal(db, workspace_id, schema).await?).into()),
            Step::Probe => probe_then_claim(db, ddl, workspace_id, schema).await?,
            Step::Create => create_and_record(db, ddl, workspace_id, schema).await?,
        };
        if done {
            return Ok(());
        }
        // A conditional write another caller beat: read the row again.
    }
    Err(RegistryError::Ddl(PreviewDdlError::Backend(format!(
        "{schema:?} kept changing while it was being created; retry the write"
    ))))
}

/// An unclaimed row: claim it when Airhouse has no such schema, refuse it when
/// it does. `Ok(false)`: the row moved on (claimed or refused by another
/// caller, or just claimed here), so read it again.
async fn probe_then_claim(
    db: &DatabaseConnection,
    ddl: &dyn SchemaCreator,
    workspace_id: Uuid,
    schema: &str,
) -> Result<bool, RegistryError> {
    let present = ddl.schema_exists(schema).await.map_err(ddl_error)?;
    let mut values: Vec<sea_orm::Value> = vec![workspace_id.into(), schema.into()];
    if after_probe(present) == Probed::Claim {
        exec(db, CLAIM_SQL, values).await?;
        return Ok(false);
    }
    let why = not_the_previews(schema);
    values.push(why.clone().into());
    if exec(db, REFUSE_UNCLAIMED_SQL, values).await? == 0 {
        return Ok(false);
    }
    tracing::warn!(%workspace_id, %schema, "previews: refusing a preview schema that already \
        existed; it is not the preview's to write into or drop");
    Err(Refused(format!("{why}; the preview will not write into it")).into())
}

/// A claimed row: create the schema, or adopt it when it is there, and record
/// it. `Ok(false)`: the row was dropped or refused meanwhile; read it again.
async fn create_and_record(
    db: &DatabaseConnection,
    ddl: &dyn SchemaCreator,
    workspace_id: Uuid,
    schema: &str,
) -> Result<bool, RegistryError> {
    let created = after_create(ddl.create_schema(schema).await).map_err(ddl_error)?;
    if created == Created::Adopted {
        tracing::info!(%workspace_id, %schema, "previews: adopting a preview schema created \
            under the row's claim but not yet recorded");
    }
    let values = vec![workspace_id.into(), schema.into()];
    Ok(exec(db, RECORD_SQL, values).await? == 1)
}

async fn read(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    schema: &str,
) -> Result<RowState, RegistryError> {
    let row = sea_orm::ConnectionTrait::query_one_raw(
        db,
        Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            READ_SQL,
            [workspace_id.into(), schema.into()],
        ),
    )
    .await?;
    let Some(row) = row else {
        return Ok(RowState::Gone);
    };
    Ok(if row.try_get::<bool>("", "created")? {
        RowState::Created
    } else if row.try_get::<bool>("", "refused")? {
        RowState::Refused
    } else if row.try_get::<bool>("", "claimed")? {
        RowState::Claimed
    } else {
        RowState::Unclaimed
    })
}

fn gone(schema: &str) -> RegistryError {
    RegistryError::Ddl(PreviewDdlError::Backend(format!(
        "{schema:?} was dropped while it was being created; retry the write"
    )))
}

fn ddl_error(e: PreviewDdlError) -> RegistryError {
    match e {
        PreviewDdlError::Refused(refused) => refused.into(),
        other => RegistryError::Ddl(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A claimed row whose schema is present (its creator was cut off after
    /// Airhouse made it, or a racing claimant just made it) is adopted.
    #[test]
    fn claimed_and_present_adopts() {
        assert_eq!(step_for(RowState::Claimed), Step::Create);
        let present = Err(PreviewDdlError::AlreadyExists("there".into()));
        assert_eq!(after_create(present).unwrap(), Created::Adopted);
    }

    /// A claimed row whose schema is absent (its creator was cut off before
    /// `CREATE SCHEMA` ran) is created.
    #[test]
    fn claimed_and_absent_creates() {
        assert_eq!(step_for(RowState::Claimed), Step::Create);
        assert_eq!(after_create(Ok(())).unwrap(), Created::Made);
    }

    /// An unclaimed row whose schema is already there: someone else's.
    #[test]
    fn present_before_any_claim_is_refused() {
        assert_eq!(step_for(RowState::Unclaimed), Step::Probe);
        assert_eq!(after_probe(true), Probed::NotOurs);
        assert_eq!(after_probe(false), Probed::Claim);
        assert_eq!(step_for(RowState::Refused), Step::Refuse);
    }

    /// A backend failure under a claim fails the write and keeps the claim,
    /// so the retry adopts or creates.
    #[test]
    fn a_failed_create_is_an_error_not_a_decision() {
        let lost = Err(PreviewDdlError::Backend("timed out".into()));
        assert!(matches!(
            after_create(lost),
            Err(PreviewDdlError::Backend(_))
        ));
        assert_eq!(step_for(RowState::Created), Step::Done);
        assert_eq!(step_for(RowState::Gone), Step::Retry);
    }

    /// The claim and the refusal share one condition, so at most one lands.
    #[test]
    fn claim_and_refusal_exclude_each_other() {
        let condition = |sql: &str| sql.split_once("WHERE").unwrap().1.to_string();
        assert_eq!(condition(CLAIM_SQL), condition(REFUSE_UNCLAIMED_SQL));
        assert!(CLAIM_SQL.contains(concat!("NOT ", claim_held!())));
    }
}
