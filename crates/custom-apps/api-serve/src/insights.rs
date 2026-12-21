//! The reserved paths of session insights: the recorder and the survey widget
//! (`GET`), and the chunks and answers they post (`POST`). Classified and
//! answered here so the serve path's own dispatch holds one arm for all four.
//!
//! Like the beacon, each is answered after the app's own authentication and
//! access check, so it inherits exactly the viewers who can open the app; the
//! platform checker's pages post nothing that is kept.

use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};

use super::ServeContext;

/// One of the four insights paths under `__oxy/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InsightsPath {
    /// `GET __oxy/replay.js` — the session recorder (`replay::script`).
    ReplayScript,
    /// `POST __oxy/replay` — one recording chunk (`replay::ingest`).
    Replay,
    /// `GET __oxy/survey.js` — the survey widget (`surveys::script`).
    SurveyScript,
    /// `POST __oxy/survey` — one survey answer (`surveys::ingest`).
    Survey,
}

/// Which insights path `name` (bundle-relative, prefix stripped) and `method`
/// ask for. A wrong verb is not one, so it falls to the caller's unknown.
pub(super) fn classify(name: &str, method: &Method) -> Option<InsightsPath> {
    let prefix = oxy_custom_apps::asset_manifest::RESERVED_PLATFORM_PREFIX;
    let is = |path: &str| name == path.trim_start_matches(prefix);
    match *method {
        Method::GET if is(crate::client::REPLAY_SCRIPT_PATH) => Some(InsightsPath::ReplayScript),
        Method::POST if is(crate::client::REPLAY_PATH) => Some(InsightsPath::Replay),
        Method::GET if is(crate::client::SURVEY_SCRIPT_PATH) => Some(InsightsPath::SurveyScript),
        Method::POST if is(crate::client::SURVEY_PATH) => Some(InsightsPath::Survey),
        _ => None,
    }
}

impl ServeContext {
    pub(super) async fn answer_insights(
        &self,
        path: InsightsPath,
        body: axum::body::Body,
    ) -> Response {
        match path {
            InsightsPath::ReplayScript => crate::replay::script::response(&self.headers),
            InsightsPath::SurveyScript => crate::surveys::script::response(&self.headers),
            // The checker's pages are the platform looking at a build, not
            // anyone using it: taken and dropped, like its beacon.
            _ if !self.records_usage() => StatusCode::NO_CONTENT.into_response(),
            // The opt-in is the serving build's, checked here and not only by
            // the page not loading the recorder: a tab still open on an older
            // build, or the app's own script, must not record an app whose
            // live build turned replay off or opted out of usage analytics.
            InsightsPath::Replay => match self.serving_recording().await {
                Some(insights) => self.ingest_replay(body, insights.screen_params).await,
                None => StatusCode::NO_CONTENT.into_response(),
            },
            InsightsPath::Survey => self.ingest_survey(body).await,
        }
    }

    /// The insights settings of the build this environment serves now, when
    /// that build records sessions: its asset manifest's `insights.replay`,
    /// which `analytics: false` overrides. `None` records nothing.
    async fn serving_recording(&self) -> Option<oxy_custom_apps::insights::InsightsPrefs> {
        let manifest = self.serving_manifest().await;
        if !records_replay(manifest.as_ref()) {
            return None;
        }
        manifest.map(|m| m.client.insights)
    }

    /// The asset manifest of the build this environment serves now. Every read
    /// here is cached (the environment's builds, the build row, the manifest),
    /// so a chunk or an answer costs no round trip in the steady state.
    async fn serving_manifest(&self) -> Option<oxy_custom_apps::asset_manifest::AssetManifest> {
        let serving = &self.request.serving;
        let (build_pk, _) = super::build_to_serve(
            &self.request.db,
            &self.request.app,
            &self.environment,
            &serving.environments,
        )
        .await;
        let build = super::sources::load_build(&self.request.db, serving.app_id, build_pk?)
            .await
            .ok()?;
        super::sources::load_asset_manifest(serving.app_id, &build.build_id).await
    }

    async fn ingest_replay(&self, body: axum::body::Body, screen_params: Vec<String>) -> Response {
        let Some(bytes) = bounded(body, crate::replay::ingest::MAX_BODY_BYTES).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let (app, user) = (&self.request.app, &self.request.user);
        let origin = crate::replay::ingest::ReplayOrigin {
            app_id: app.id,
            org_id: app.org_id,
            user_id: user.id,
            user_email: user.email.clone().unwrap_or_default(),
            environment: self.environment.name(),
            build_id: self.runtime.build_id.clone(),
            base_path: self.runtime.base_path.clone(),
            app_slug: app.slug.clone(),
            screen_params,
        };
        crate::replay::ingest::handle(origin, &self.headers, bytes).await
    }

    async fn ingest_survey(&self, body: axum::body::Body) -> Response {
        let Some(bytes) = bounded(body, crate::surveys::ingest::MAX_BODY_BYTES).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let (app, user) = (&self.request.app, &self.request.user);
        // A survey shows whether or not the build records, so its screen rule
        // is read here and not only with the recording opt-in.
        let screen_params = self
            .serving_manifest()
            .await
            .map(|m| m.client.insights.screen_params)
            .unwrap_or_default();
        let origin = crate::surveys::ingest::SurveyOrigin {
            app_id: app.id,
            user_id: user.id,
            user_email: user.email.clone().unwrap_or_default(),
            environment: self.environment.name(),
            base_path: self.runtime.base_path.clone(),
            screen_params,
            app_slug: app.slug.clone(),
        };
        crate::surveys::ingest::handle(origin, &self.headers, bytes).await
    }
}

/// The body, or `None` past `limit` (refused before the handler's own check).
async fn bounded(body: axum::body::Body, limit: usize) -> Option<axum::body::Bytes> {
    axum::body::to_bytes(body, limit).await.ok()
}

/// Whether a build with `manifest` records sessions. A build with no asset
/// manifest never asked for insights, so it records nothing.
pub(super) fn records_replay(
    manifest: Option<&oxy_custom_apps::asset_manifest::AssetManifest>,
) -> bool {
    manifest.is_some_and(|m| m.client.insights.records(m.client.analytics))
}
