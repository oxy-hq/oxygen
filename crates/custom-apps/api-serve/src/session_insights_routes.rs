//! Session insights' console reads on the public router: recordings, heatmaps,
//! forms, who is in the app now, and the model-written notes.
//!
//! They authenticate inline like their public neighbours, and authorize more
//! narrowly than opening the app: each handler asks for an app admin
//! (`replay::read::admin_gate`), the gate the operator logs in
//! `oxy-api-custom-apps-operate` take too, since what a person did on a screen
//! is not the app's own data that every member may already see. All FleetOk:
//! ClickHouse reads, build-store maps and the asset bucket.

use axum::Router;
use axum::routing::get;

use crate::{insights_ai, replay};

pub fn session_insights_routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        // Session replay (`insights.replay`): list, play, a viewer's privacy delete.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays",
            get(replay::read::list_replays).delete(replay::read::delete_user_replays),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/{recording_id}",
            get(replay::read::get_replay),
        )
        // Who is in the app now. A static segment, so it wins over `{recording_id}`.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/live",
            get(replay::heatmap::live),
        )
        // What the session list can be narrowed to over a window. Static, like `live`.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/facets",
            get(replay::facets::replay_facets),
        )
        // Form analytics from the same recordings: the forms, then one form's fields.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/forms",
            get(replay::forms::forms),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/forms/fields",
            get(replay::forms::form_fields),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/heatmap",
            get(replay::heatmap::heatmap),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/heatmap/screens",
            get(replay::heatmap::heatmap_screens),
        )
        // Model-written insights: queue one (notes, a digest, an answer), read them.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/insights/ai",
            get(insights_ai::routes::get_insights).post(insights_ai::routes::ask_insight),
        )
}
