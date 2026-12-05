//! The usage count a sandbox agent token's request gets on the two paths that
//! authenticate inline, `/fn` and `/logs`, and so sit outside `/api`'s usage
//! layer. The token is noted by the resolver (`oxy_custom_apps::usage_probe`,
//! which holds the scope); the count is taken here, into `oxy-authn`'s usage
//! accumulator. Moved up from `oxy_custom_apps::usage_probe` (domain CA5).

use std::future::Future;

use oxy_authn::token::usage::{self, UsageSample};
use oxy_custom_apps::usage_probe::counting;
use oxy_telemetry::http_trace::RequestTokenId;

/// Counts one request against the **new-format API token** it used — personal,
/// service-account, `ci` or sandbox agent — on the two paths that authenticate
/// inline and so sit outside `/api`'s usage layer: `/fn` and `/logs`. What is
/// recorded is what that layer records — the token id, the response status,
/// the client address and user agent, and the route template — and the token
/// id is put on the response for the request span.
///
/// Free for everyone else, and cheap for the token: whether to count is read
/// off the presented prefix (`presents_api_token`, one header look and no
/// database read), the token's id is the one authentication resolved anyway,
/// and the sample goes to the in-memory accumulator the `/api` layer feeds. A
/// session, an anonymous request and a legacy key present no such prefix and
/// run their handler exactly as before — the serving chain stays fully cached
/// for them, and a legacy key is counted here no more than it ever was.
pub struct UsageProbe(Option<(Option<String>, Option<String>)>);

impl UsageProbe {
    pub fn of(headers: &axum::http::HeaderMap) -> Self {
        Self(
            oxy_shared::token_shape::presents_api_token(headers).then(|| {
                (
                    oxy_shared::forwarded::client_ip(headers),
                    oxy_shared::forwarded::user_agent(headers),
                )
            }),
        )
    }

    /// Run `handler`; count its response if the token authenticated.
    pub async fn counted<B, F>(self, route: &'static str, handler: F) -> axum::http::Response<B>
    where
        F: Future<Output = axum::http::Response<B>>,
    {
        let Some((ip, user_agent)) = self.0 else {
            return handler.await;
        };
        let (mut response, token_id) = counting(handler).await;
        let Some(token_id) = token_id else {
            return response;
        };
        response
            .extensions_mut()
            .insert(RequestTokenId(token_id.to_string()));
        usage::record(UsageSample {
            token_id,
            status: response.status().as_u16(),
            ip,
            user_agent,
            route: Some(route.to_string()),
            at: chrono::Utc::now(),
        });
        response
    }
}
