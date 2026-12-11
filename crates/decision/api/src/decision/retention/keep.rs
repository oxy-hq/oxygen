//! What every prune keeps, whatever its age, and which runs it may consider at all.

/// The statuses a run ends in. A run in any other (`queued`, `running`) may still be
/// resumed, and resume reads its stored batches.
pub(super) const FINISHED: &str = "('done', 'partial', 'failed', 'cancelled')";

/// `kept`: for every reader of a decision's runs, the newest `done` run of each mode in each
/// environment. A reader is everyone (`''`), the app that started the run, and each app
/// whose build listed the decision when it was queued (`listed_apps`): `ctx.math.latestRun`
/// answers an app the newest done run it may read, and the scheduled job that applies a
/// decision reads that run's detail back (`ctx.math.detail`). A run with no environment is
/// production's, as `latestRun` and the run list read it.
///
/// Only `done` counts: `latestRun` never answers a partial, failed or cancelled run.
pub(super) const KEPT_CTE: &str = "\
kept AS (
    SELECT DISTINCT ON (k.workspace_id, k.decision_name, k.mode, k.env, k.reader) k.run_id
    FROM (
        SELECT d.run_id, d.workspace_id, d.decision_name, d.mode, d.finished_at,
               COALESCE(d.environment, 'production') AS env, x.reader
        FROM decision_runs d
        CROSS JOIN LATERAL (
            SELECT ''::text AS reader
            UNION SELECT d.app_slug
            UNION SELECT jsonb_array_elements_text(
                CASE WHEN jsonb_typeof(d.listed_apps) = 'array' THEN d.listed_apps
                     ELSE '[]'::jsonb END)
        ) x
        WHERE d.status = 'done' AND x.reader IS NOT NULL
    ) k
    ORDER BY k.workspace_id, k.decision_name, k.mode, k.env, k.reader,
             k.finished_at DESC NULLS LAST, k.run_id DESC
)";
