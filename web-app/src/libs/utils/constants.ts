/**
 * The well-known nil-UUID workspace ID. Mirrors
 * `CLI_WORKSPACE_ID` in `crates/kernel/shared/src/cli_workspace.rs`, the CLI's
 * single-tenant id (added by the backend PR this one is stacked on, which also
 * removed the `--local` serve mode that mounted a workspace under it). The
 * remaining uses here are fallbacks for a missing workspace id.
 */
export const LOCAL_WORKSPACE_ID = "00000000-0000-0000-0000-000000000000";

/**
 * The well-known nil-UUID organization ID used in local mode. Mirrors the
 * workspace convention above: when there is no current org (local mode, or
 * cloud mode before the org dispatcher runs), endpoints that take an
 * `org_id` query parameter receive this stand-in instead of throwing on the
 * frontend. The backend will reject it with 403 if no matching org exists,
 * which is the correct user-facing signal.
 */
