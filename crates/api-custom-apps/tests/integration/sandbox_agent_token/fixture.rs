//! A sandbox agent token, as a handler or an op sees it — and a real one:
//! stored the way the token route stores one, for the minter of a session, and
//! presented to the routers production mounts.
//!
//! Minted and ended through the token domain (`oxy_authn::token`), not the token
//! routes: those are `oxy-api-identity`'s, and one surface may not depend on
//! another, not even for its tests (`internal-docs/domain-boundaries.md` S3).
//! What the routes add — who may mint, the org's policy, the lifecycle audit
//! row, a token ending itself — is tested in `oxy-server`'s
//! `token_auth::sandbox_agent*`, which mounts both surfaces.

use crate::publishing::publish;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use chrono::{Duration, Utc};
use entity::{api_tokens, app_admins, apps, users};
use oxy_authn::token::credential::source;
use oxy_authn::token::personal::{self, NewToken};
use oxy_authn::token::sandbox::{self, GrantedApp, NewSandboxToken};
use oxy_authn::token::{AppSandboxGrant, StoredKind};
use oxy_authn::user::LOCAL_GUEST_EMAIL;
use oxy_authz::AuthenticatedUser;
use oxy_authz::CredentialContext;
use oxy_authz::{PlatformRole, RoleCeiling, TokenGrant};
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection};
use sea_orm::{EntityTrait, QueryFilter};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{FnCall, FunctionSpec, Tenant, call_function_with};
use crate::custom_app_functions_fixture::{seeded_tenant, serve_router};
use crate::sandbox_publish::{app_row, bundle, input};

pub(crate) const APP: &str = "sbx-agent";
pub(crate) const BOUNDARY: &str = "sbx-agent-boundary";

pub(crate) async fn app_model(db: &DatabaseConnection, id: Uuid) -> apps::Model {
    apps::Entity::find_by_id(id)
        .one(db)
        .await
        .expect("read the app")
        .expect("the app")
}

/// The credential admission builds for token `token_id`, minted by the guest
/// and granted `app`.
pub(crate) fn credential(t: &Tenant, token_id: Uuid, app: &apps::Model) -> CredentialContext {
    CredentialContext::from(oxy_authz::CredentialFields {
        token_id,
        kind: StoredKind::SandboxAgent,
        principal_user_id: t.guest_id,
        all_access: false,
        platform: true,
        partner: false,
        name: "agent".into(),
        display_prefix: "oxy_sbx_Ab3x".into(),
        grants: vec![TokenGrant {
            org_id: app.org_id,
            workspace_id: Some(app.project_id),
            ceiling: RoleCeiling::Admin,
        }],
        app_publish: Vec::new(),
        app_sandbox: vec![AppSandboxGrant {
            org_id: app.org_id,
            app_id: app.id,
            staging: false,
        }],
        blocked_orgs: Vec::new(),
        service_account: None,
        expires_at: Some(chrono::Utc::now() + chrono::Duration::hours(8)),
        app_access: None,
    })
}

/// The guest, on a sandbox agent token granted `app`, as a request's actor.
pub(crate) fn token_actor(t: &Tenant, token_id: Uuid, app: &apps::Model) -> RequestActor {
    let credential = credential(t, token_id, app);
    let mut actor = RequestActor::session(AuthenticatedUser {
        id: t.guest_id,
        email: Some(LOCAL_GUEST_EMAIL.to_string()),
        name: "Guest".to_string(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: Some(credential.clone()),
    });
    actor.credential = Some(credential);
    actor
}

/// Two functions, told apart across builds by `mark`. `whoami` is the route
/// call: it reports its build, its channel, the caller's app role and a
/// secret, and makes a third-party write when asked. `smoke` is the check:
/// the same write, which the non-production policy holds.
pub(crate) fn functions(mark: &str) -> Vec<FunctionSpec> {
    // `FunctionSpec::js` is `&'static str`; a test leaks two short strings.
    let marked = |js: &str| -> &'static str {
        Box::leak(format!("const MARK = {mark:?};\n{js}").into_boxed_str())
    };
    vec![
        FunctionSpec {
            name: "whoami",
            manifest: json!({ "route": true }),
            js: marked(WHOAMI_JS),
        },
        FunctionSpec {
            name: "smoke",
            manifest: json!({ "check": true }),
            js: marked(SMOKE_JS),
        },
    ]
}

const WHOAMI_JS: &str = r#"
export default async (req, ctx) => {
  const { write } = JSON.parse(req.body || "{}");
  const out = { build: MARK, channel: ctx.channel, role: ctx.user.appRole ?? null, secret: ctx.env.TOKEN ?? null };
  if (write) out.write = (await ctx.fetch("https://api.example.com/orders", { method: "POST", body: "{}" })).status;
  return Response.json(out);
};
"#;

const SMOKE_JS: &str = r#"
export default async (req, ctx) => {
  const held = await ctx.fetch("https://api.example.com/orders", { method: "POST", body: "{}" });
  return Response.json({ build: MARK, channel: ctx.channel, write: held.status });
};
"#;

pub(crate) fn tarball(slug: &str, mark: &str) -> Vec<u8> {
    bundle(
        slug,
        &functions(mark),
        json!({ "env": { "TOKEN": {} } }),
        &[],
    )
}

/// A real sandbox agent token and everything around it: the tenant, the app
/// it is granted, the minter's browser session, and the token's secret.
pub(crate) struct Agent {
    pub t: Tenant,
    pub app: apps::Model,
    pub token_id: Uuid,
    pub secret: String,
    /// The minter's browser session, for what only a person does.
    pub cookie: String,
}

/// `slug` published to production and to staging, as the guest.
pub(crate) async fn published(t: &Tenant, slug: &str) -> apps::Model {
    let mut production = input(t, slug, "agent-prod", tarball(slug, "production"));
    production.promote = true;
    let app_id = publish(production).await.expect("production").app_id;
    publish(input(t, slug, "agent-stg", tarball(slug, "staging")))
        .await
        .expect("staging");
    app_row(&t.db, app_id).await
}

/// Make the guest Oxy staff by a **grant row** — a Global Admin over every
/// org — not by `OXY_OWNER`: a grant row is what can be taken away. Then the
/// grant cache is dropped, as the grant API drops it after every write: the
/// guest's earlier requests (the publishes above) cached it as no one.
pub(crate) async fn grant_staff(db: &DatabaseConnection, email: &str) {
    app_admins::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        email: ActiveValue::Set(email.to_string()),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        role: ActiveValue::Set(PlatformRole::GlobalAdmin.as_str().to_string()),
        scope_all: ActiveValue::Set(true),
        updated_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed the staff grant");
    oxy_server_authz::globals::invalidate_admin_cache();
}

/// Take the minter's staff grant away. No cache is touched: a sandbox agent
/// token must see this on its next request by itself.
pub(crate) async fn revoke_staff(db: &DatabaseConnection, email: &str) {
    app_admins::Entity::delete_many()
        .filter(app_admins::Column::Email.eq(email))
        .exec(db)
        .await
        .expect("delete the staff grant");
}

async fn guest_row(t: &Tenant) -> users::Model {
    users::Entity::find_by_id(t.guest_id)
        .one(&t.db)
        .await
        .expect("read the guest")
        .expect("the guest")
}

/// A browser session for `user`, as the `Cookie` header carries it.
pub(crate) async fn session_of(user: users::Model) -> String {
    let jwt = oxy_surface_core::session::create_auth_token(
        &oxy_authn::session_authn::SessionKeyAuthn::new(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        &oxy_platform::ProcessPlatformDb,
        user,
    )
    .await
    .expect("mint a session");
    format!("oxy_session={jwt}")
}

/// The seeded tenant with its app on a production and a staging build, the
/// guest made staff by a grant row, authentication switched on, and a token
/// minted for the app under the guest's session through the real route.
pub(crate) async fn agent() -> Agent {
    let t = seeded_tenant().await;
    let app = published(&t, APP).await;
    grant_staff(&t.db, LOCAL_GUEST_EMAIL).await;
    // SAFETY: nextest runs each test in its own process.
    unsafe { std::env::set_var("OXY_API_URL", "https://app-dev.oxygen-hq.com") };
    oxy_authn::built_in::set_auth_configured(true);
    oxy_authn::token::cache::clear();
    let cookie = session_of(guest_row(&t).await).await;
    let (token_id, secret) = mint(&cookie, &[app.id]).await;
    Agent {
        t,
        app,
        token_id,
        secret,
        cookie,
    }
}

/// Mint a sandbox agent token for `apps` under the session `cookie`, with the
/// kind's default lifetime.
pub(crate) async fn mint(cookie: &str, apps: &[Uuid]) -> (Uuid, String) {
    mint_with(cookie, "agent", apps, false, sandbox::DEFAULT_HOURS).await
}

/// Mint a sandbox agent token for `apps` as the user `cookie` is a session of,
/// granted each app's staging too when `staging`, ending `hours` from now:
/// `oxy_authn::token::sandbox::create`, which `POST /api/user/tokens` ends in.
pub(crate) async fn mint_with(
    cookie: &str,
    name: &str,
    apps: &[Uuid],
    staging: bool,
    hours: i64,
) -> (Uuid, String) {
    let minter = session_user(cookie).await;
    let db = establish_connection().await.expect("connect");
    let mut granted = Vec::new();
    for id in apps {
        let app = app_model(&db, *id).await;
        granted.push(GrantedApp {
            org_id: app.org_id,
            app_id: app.id,
        });
    }
    let minted = sandbox::create(
        &db,
        NewSandboxToken {
            minter,
            name: name.to_string(),
            apps: granted,
            staging,
            expires_at: Utc::now() + Duration::hours(hours),
            source: source::UI,
        },
    )
    .await
    .expect("mint a sandbox agent token");
    (minted.row.id, minted.secret)
}

/// A personal access token named `name` for the user `cookie` is a session of,
/// as a body naming nothing else mints one: all-access, no standing, the
/// default lifetime. `(token id, secret)`.
pub(crate) async fn mint_personal(cookie: &str, name: &str) -> (Uuid, String) {
    let user_id = session_user(cookie).await;
    let db = establish_connection().await.expect("connect");
    let minted = personal::create(
        &db,
        NewToken {
            user_id,
            name: name.to_string(),
            all_access: true,
            platform: false,
            partner: false,
            grants: Vec::new(),
            expires_at: Some(Utc::now() + Duration::days(personal::DEFAULT_LIFETIME_DAYS)),
            source: source::UI,
        },
    )
    .await
    .expect("mint a personal token");
    (minted.row.id, minted.secret)
}

/// End token `token_id` as `by` did, the way the token routes end one: the row
/// revoked, then the credential cache told, so the next request reads it.
pub(crate) async fn revoke(db: &DatabaseConnection, token_id: Uuid, by: Uuid, reason: &str) {
    let row = api_tokens::Entity::find_by_id(token_id)
        .one(db)
        .await
        .expect("read the token")
        .expect("the token");
    personal::revoke(db, row, by, reason)
        .await
        .expect("revoke the token");
    oxy_authn::token::cache::invalidate_token(token_id);
}

/// The user a `Cookie` header's session belongs to.
async fn session_user(cookie: &str) -> Uuid {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, cookie.parse().expect("a cookie header"));
    let sub = oxy_surface_core::session::session_cookie_user_id(
        &oxy_authn::session_authn::SessionKeyAuthn::new(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        &headers,
    )
    .await
    .expect("a live session");
    Uuid::parse_str(&sub).expect("a user id")
}

/// The flat `/api` tree as `oxy-app` mounts it, with the custom-app surface
/// passed in once, as `oxy-server` hands it over.
pub(crate) fn api_router() -> axum::Router {
    crate::custom_app_functions_fixture::flat_api_router()
}

async fn answer(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("read the body");
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, body)
}

/// One request to the flat `/api` tree. A body that is not JSON comes back
/// as a string.
pub(crate) async fn send(
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = match body {
        Some(json) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let request = request.body(body).expect("request");
    answer(api_router().oneshot(request).await.expect("oneshot")).await
}

/// One request with a raw body to the flat `/api` tree, answered with its
/// status, headers and bytes: for a body, or an answer, that is not JSON.
pub(crate) async fn send_raw(
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(body)).expect("request");
    let response = api_router().oneshot(request).await.expect("oneshot");
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .expect("read the body");
    (status, headers, bytes.to_vec())
}

impl Agent {
    pub(crate) fn bearer(&self) -> String {
        format!("Bearer {}", self.secret)
    }

    /// The token ends itself, as its own `DELETE /api/auth/token` does.
    pub(crate) async fn end(&self) {
        revoke(&self.t.db, self.token_id, self.t.guest_id, "self").await;
    }

    /// Whether `/api` still admits the token: a read of its own app's
    /// environments, which it reaches while it is alive.
    pub(crate) async fn admitted(&self) -> StatusCode {
        self.app_get("environments").await.0
    }

    /// One request to `/api` with the token.
    pub(crate) async fn api(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        send(method, uri, &[("authorization", &self.bearer())], body).await
    }

    pub(crate) async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.api("GET", uri, None).await
    }

    /// `/customer-apps/<this app>/<rest>` with the token.
    pub(crate) async fn app_get(&self, rest: &str) -> (StatusCode, Value) {
        self.get(&format!("/customer-apps/{}/{rest}", self.app.id))
            .await
    }

    /// Create the sandbox `name` of the token's app, by route.
    pub(crate) async fn create(&self, name: &str) -> (StatusCode, Value) {
        let uri = format!("/customer-apps/{}/environments", self.app.id);
        self.api("POST", &uri, Some(json!({ "name": name }))).await
    }

    /// `POST /customer-apps/publish` as `oxyc publish` sends it: the bundle
    /// marked `mark`, the given text `fields` beside the app and workspace.
    pub(crate) async fn publish(&self, mark: &str, fields: &[(&str, &str)]) -> (StatusCode, Value) {
        publish_as(&self.bearer(), &self.t, &self.app.slug, mark, fields).await
    }

    /// `POST …/fn/<name>` of the token's app over the serve route, with the
    /// token; `environment` is sent as `X-Oxy-App-Env` when given.
    pub(crate) async fn call(&self, environment: Option<&str>, name: &str, body: Value) -> FnCall {
        self.call_app(&self.app.slug, environment, name, body).await
    }

    pub(crate) async fn call_app(
        &self,
        slug: &str,
        environment: Option<&str>,
        name: &str,
        body: Value,
    ) -> FnCall {
        let bearer = self.bearer();
        let mut headers = vec![("authorization", bearer.as_str())];
        if let Some(environment) = environment {
            headers.push(("x-oxy-app-env", environment));
        }
        call_function_with(&self.t.org_slug, slug, name, body, &headers).await
    }
}

/// The multipart publish, with the credential `authorization` carries.
pub(crate) async fn publish_as(
    authorization: &str,
    t: &Tenant,
    slug: &str,
    mark: &str,
    fields: &[(&str, &str)],
) -> (StatusCode, Value) {
    let (workspace, org) = (demo_workspace_id().to_string(), t.org_id.to_string());
    let mut all = vec![
        ("app", slug),
        ("project", workspace.as_str()),
        ("org_id", org.as_str()),
    ];
    all.extend_from_slice(fields);
    let request = Request::builder()
        .method("POST")
        .uri("/customer-apps/publish")
        .header("authorization", authorization)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart(&all, &tarball(slug, mark))))
        .expect("request");
    answer(api_router().oneshot(request).await.expect("oneshot")).await
}

/// The multipart body `oxyc publish` sends: text `fields`, then the bundle.
pub(crate) fn multipart(fields: &[(&str, &str)], tarball: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        let part = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        );
        body.extend_from_slice(part.as_bytes());
    }
    let file = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"bundle\"; \
         filename=\"bundle.tar.gz\"\r\nContent-Type: application/gzip\r\n\r\n"
    );
    body.extend_from_slice(file.as_bytes());
    body.extend_from_slice(tarball);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// One request to the custom-app serve route, with `headers`.
pub(crate) async fn serve(method: &str, uri: &str, headers: &[(&str, &str)]) -> StatusCode {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::empty()).expect("request");
    serve_router()
        .oneshot(request)
        .await
        .expect("oneshot")
        .status()
}
