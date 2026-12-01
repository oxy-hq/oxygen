//! Home widgets: each app's live cards on the Oxygen home, and their buttons.
//!
//! - `GET /api/home/widgets?org=<slug>` — every widget of every app the caller
//!   can open in that org, each with its view or why there is none.
//! - `POST /api/home/widgets/{app_id}/{widget}/actions/{action}` — press a
//!   button.
//! - `GET`/`PUT /api/home/preferences?org=<slug>` — a person's own choices
//!   (`preferences`): the copies they hid, and whether Today shows.
//!
//! Flat, like `GET /api/me/apps`: no tenant in the path, so every app is
//! decided here by the `AppAccess` ring, and every function then runs on the
//! caller's own credential through the app's function route. Production only.
//! Design: `internal-docs/home-widgets.md`.

pub mod describe;
pub mod layout_routes;
pub mod layout_store;
pub mod load;
pub mod preferences;
pub mod preferences_store;
pub mod run;
pub mod viewer;

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::StreamExt;
use oxy_app_core::AppState;
use oxy_app_core::custom_app_environment::AppEnvironment;
use oxy_app_core::function_seam::FunctionRuntime;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_auth::extractor::AuthenticatedUserExtractor;
use oxy_auth::types::AuthenticatedUser;
use oxy_notifications::widgets::layout::{
    CatalogEntry, Drawn, Layout, Viewer, read, resolve, visible, without,
};
use oxy_notifications::widgets::view::{MAX_INPUT_BYTES, MAX_KEY_CHARS};
use oxy_platform::db::establish_connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::instrument;
use uuid::Uuid;

use load::WidgetApp;
use preferences::Preferences;
use run::{Caller, Press, Pressed, WidgetCard};

/// Widgets read at once: enough that one slow app does not hold up the home,
/// few enough that one home load is not a burst on the function fleet.
const CONCURRENT_READS: usize = 6;

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub org: String,
}

#[derive(Debug, Serialize)]
pub struct ListResponse {
    pub widgets: Vec<WidgetCard>,
    /// The sections the home draws, in the org layout's order; a widgets group
    /// lists its copies by `key`.
    pub sections: Vec<SectionOut>,
    /// Copies the caller hid, of those they could otherwise see: what a "show
    /// again" list names. They are not run and not in `widgets`.
    pub hidden: Vec<HiddenCard>,
    /// The caller's choice about Today: `"shown"` or `"hidden"`. Echoed; the
    /// widgets are returned either way (the top bar's panel shows them).
    pub today: &'static str,
}

/// A copy the caller hid.
#[derive(Debug, Serialize)]
pub struct HiddenCard {
    pub key: String,
    pub title: String,
    pub app: WidgetApp,
}

/// One section of the home as the web app draws it.
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SectionOut {
    Widgets {
        title: Option<String>,
        items: Vec<String>,
    },
    Apps,
    Insights,
}

impl ListResponse {
    fn empty() -> Self {
        Self {
            widgets: vec![],
            sections: vec![
                SectionOut::Widgets {
                    title: None,
                    items: vec![],
                },
                SectionOut::Apps,
                SectionOut::Insights,
            ],
            hidden: vec![],
            today: Preferences::default().today(),
        }
    }
}

/// `GET /api/home/widgets?org=<slug>`
#[instrument(skip_all, fields(org = %q.org))]
pub async fn list(
    State(state): State<AppState>,
    runtime: Option<Extension<Arc<dyn FunctionRuntime>>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Response {
    let path = "/api/home/widgets";
    match oxy_app_core::custom_app_env_request::guard(&Method::GET, path, &headers) {
        Err(refused) => return *refused,
        // The home links to production; a staging or sandbox host has no widgets.
        Ok(env) if env != AppEnvironment::Production => {
            return Json(ListResponse::empty()).into_response();
        }
        Ok(_) => {}
    }
    let Some(Extension(runtime)) = runtime else {
        tracing::error!("home widgets asked for on a server with no function runtime");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let home = match widget_apps(&user, &q.org).await {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    // The org's layout, resolved against what this person can open: a widget of
    // an app they cannot open is simply not in their catalog. Then narrowed to
    // what it is for them (`for`) and to what they have not hidden, all before
    // any function runs.
    let catalog = load::catalog(&home.apps);
    let entries: Vec<CatalogEntry> = catalog.iter().map(|(e, _)| e.clone()).collect();
    let drawn = visible(resolve(home.layout.as_ref(), &entries), &home.viewer);
    let hidden = hidden_cards(&drawn, &catalog, &entries, &home.prefs.hidden);
    let drawn = without(drawn, |p| home.prefs.hidden.contains(&p.key(&entries)));
    let caller = Caller {
        headers: &headers,
        preagg: preagg(&state),
        runtime: runtime.as_ref(),
    };
    // Built up front, not mapped inside the stream: a closure over borrowed
    // items in the stream's type is not `Send` for every lifetime axum asks.
    let mut reads = Vec::new();
    for placed in drawn.iter().flat_map(|d| match d {
        Drawn::Widgets { placed, .. } => placed.as_slice(),
        _ => &[],
    }) {
        let (entry, app) = &catalog[placed.index];
        let key = placed.key(&entries);
        reads.push(run::read(app, &entry.def, placed, key, &caller));
    }
    let widgets: Vec<WidgetCard> = futures::stream::iter(reads)
        .buffered(CONCURRENT_READS)
        .collect()
        .await;
    let sections = drawn.iter().map(|d| section_out(d, &entries)).collect();
    Json(ListResponse {
        widgets,
        sections,
        hidden,
        today: home.prefs.today(),
    })
    .into_response()
}

/// The drawn copies whose key is in `hidden`, in the order the home draws them.
fn hidden_cards(
    drawn: &[Drawn],
    catalog: &[(CatalogEntry, &WidgetApp)],
    entries: &[CatalogEntry],
    hidden: &[String],
) -> Vec<HiddenCard> {
    let placed = drawn.iter().flat_map(|d| match d {
        Drawn::Widgets { placed, .. } => placed.as_slice(),
        _ => &[],
    });
    placed
        .filter_map(|p| {
            let key = p.key(entries);
            let (entry, app) = &catalog[p.index];
            hidden.contains(&key).then(|| HiddenCard {
                key,
                title: p.title.clone().unwrap_or_else(|| entry.def.title.clone()),
                app: (*app).clone(),
            })
        })
        .collect()
}

fn section_out(drawn: &Drawn, entries: &[CatalogEntry]) -> SectionOut {
    match drawn {
        Drawn::Widgets { title, placed, .. } => SectionOut::Widgets {
            title: title.clone(),
            items: placed.iter().map(|p| p.key(entries)).collect(),
        },
        Drawn::Apps => SectionOut::Apps,
        Drawn::Insights => SectionOut::Insights,
    }
}

/// What one person's home is drawn from.
struct Home {
    /// The apps in the org the caller can open that declare widgets.
    apps: Vec<load::AppWidgets>,
    /// The org's layout; a stored one that no longer parses reads as none.
    layout: Option<Layout>,
    /// The caller, as a layout's `for` sees them.
    viewer: Viewer,
    /// What they chose to hide.
    prefs: Preferences,
}

/// The home's facts for `user` in `org`. Unknown facts answer 503, never an
/// empty home: "no widgets" on a blip would be a lie.
async fn widget_apps(user: &AuthenticatedUser, org: &str) -> Result<Home, StatusCode> {
    let who = viewer::asker(user, org).await?;
    let db = &who.db;
    // Not a member: no apps, and no peek at the org's layout either.
    let Some(org_id) = who.org_id else {
        return Ok(Home {
            apps: vec![],
            layout: None,
            viewer: Viewer::default(),
            prefs: Preferences::default(),
        });
    };
    let rows = load::openable_in_org(db, &who.facts, org_id)
        .await
        .map_err(internal)?;
    let apps = load::with_widgets(db, rows).await.map_err(internal)?;
    let layout = layout_store::load(db, org_id)
        .await
        .map_err(internal)?
        .and_then(|stored| read(&stored.layout));
    Ok(Home {
        apps,
        layout,
        viewer: viewer::viewer(db, user.id, user.email.as_deref(), org_id)
            .await
            .map_err(internal)?,
        prefs: preferences_store::load(db, user.id, org_id)
            .await
            .map_err(internal)?,
    })
}

#[derive(Debug, Deserialize)]
pub struct PressBody {
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub key: Option<String>,
}

/// `POST /api/home/widgets/{app_id}/{widget}/actions/{action}`
#[instrument(skip_all, fields(app = %app_id, widget = %widget, action = %action))]
pub async fn press(
    State(state): State<AppState>,
    runtime: Option<Extension<Arc<dyn FunctionRuntime>>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Path((app_id, widget, action)): Path<(Uuid, String, String)>,
    headers: HeaderMap,
    Json(body): Json<PressBody>,
) -> Response {
    // A write: production only, decided from the headers before anything is read.
    let path = format!("/api/home/widgets/{app_id}/{widget}/actions/{action}");
    if let Err(refused) =
        oxy_app_core::custom_app_env_request::guard(&Method::POST, &path, &headers)
    {
        return *refused;
    }
    if let Some(refused) = oversized(&body) {
        return refused;
    }
    let app = match pressed_app(&user, app_id).await {
        Ok(app) => app,
        Err(refused) => return refused,
    };
    let Some(def) = app.widgets.iter().find(|w| w.id == widget) else {
        return refusal(StatusCode::NOT_FOUND, "NotFound", "no such widget".into());
    };
    let Some(action_def) = def.action(&action) else {
        return refusal(
            StatusCode::CONFLICT,
            "ActionNotDeclared",
            format!("the app's live build does not declare `{action}` on `{widget}`"),
        );
    };
    let Some(Extension(runtime)) = runtime else {
        return refusal(
            StatusCode::BAD_GATEWAY,
            "FunctionFailed",
            "the function runtime is not available on this server".into(),
        );
    };
    let caller = Caller {
        headers: &headers,
        preagg: preagg(&state),
        runtime: runtime.as_ref(),
    };
    let press = Press {
        widget: def,
        action: action_def,
        input: body.input,
        key: body.key,
    };
    match run::press(&app.app, &press, &caller).await {
        Pressed::Done { message, view } => {
            Json(json!({ "ok": true, "message": message, "view": view })).into_response()
        }
        Pressed::Failed {
            status,
            error,
            message,
        } => refusal(status, &error, message),
    }
}

/// App `app_id` with its widgets, when the caller can open it. Anything else
/// is 404: an app outside their reach is not theirs to learn about.
async fn pressed_app(user: &AuthenticatedUser, app_id: Uuid) -> Result<load::AppWidgets, Response> {
    let db = establish_connection()
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let caller = oxy_server_authz::Caller::from_user(user);
    let facts = oxy_server_authz::loader::load_principal_facts_scoped(&db, &caller, false)
        .await
        .ok_or_else(|| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let not_found = || refusal(StatusCode::NOT_FOUND, "NotFound", "no such widget".into());
    let app = load::openable_app(&db, &facts, app_id)
        .await
        .map_err(|e| internal(e).into_response())?
        .ok_or_else(not_found)?;
    load::with_widgets(&db, vec![app])
        .await
        .map_err(|e| internal(e).into_response())?
        .pop()
        .ok_or_else(not_found)
}

fn oversized(body: &PressBody) -> Option<Response> {
    if body.input.to_string().len() > MAX_INPUT_BYTES {
        return Some(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "InputTooLarge",
            format!("an action's input is at most {MAX_INPUT_BYTES} bytes"),
        ));
    }
    if body
        .key
        .as_ref()
        .is_some_and(|k| k.chars().count() > MAX_KEY_CHARS)
    {
        return Some(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "KeyTooLong",
            format!("a button's key is at most {MAX_KEY_CHARS} characters"),
        ));
    }
    None
}

fn refusal(status: StatusCode, error: &str, message: String) -> Response {
    (
        status,
        Json(json!({ "ok": false, "error": error, "message": message })),
    )
        .into_response()
}

fn preagg(state: &AppState) -> PreaggCacheCtx {
    PreaggCacheCtx {
        cache: state.preagg_cache.clone(),
        renewal_threshold_secs: state.preagg_renewal_threshold_secs,
    }
}

fn internal(e: sea_orm::DbErr) -> StatusCode {
    tracing::error!("home widgets: database read failed: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod hidden_tests;
#[cfg(test)]
mod tests;
