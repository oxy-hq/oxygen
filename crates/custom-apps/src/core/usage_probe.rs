//! The token a request on `/fn` or `/logs` authenticated with, noted for the
//! usage count taken when the request ends ([`UsageProbe`]). Beside
//! [`crate::agent`], which holds the token's admission rules.
//!
//! The count itself is a port, [`UsageCounter`] (custom-apps split C7-prep):
//! it records into `oxy-authn`'s usage accumulator and names the telemetry span
//! field, which this crate names neither of, and its one implementation is
//! `oxy-server`'s (`AuthnUsageCounter`), handed to the serve surface's function
//! route and the console's log reads through their router state. It was the
//! surface's `usage::usage_probe` from domain CA5 until then.

use std::future::Future;
use std::sync::Arc;

use uuid::Uuid;

tokio::task_local! {
    /// The API token the request in flight authenticated with, for
    /// [`counting`]. Set by [`seen`], inside that scope only.
    static SEEN: std::cell::Cell<Option<Uuid>>;
}

/// Note the token a request authenticated with, for the count taken when the
/// request ends. A no-op for a session (`None`), and outside [`counting`].
pub fn seen(token_id: Option<Uuid>) {
    if let Some(token_id) = token_id {
        let _ = SEEN.try_with(|slot| slot.set(Some(token_id)));
    }
}

/// Run `work` in a scope [`seen`] writes to: its output, and the token the
/// request authenticated with, if one did.
pub async fn counting<F: Future>(work: F) -> (F::Output, Option<Uuid>) {
    SEEN.scope(std::cell::Cell::new(None), async move {
        let output = work.await;
        (output, SEEN.with(std::cell::Cell::get))
    })
    .await
}

/// One finished request a new-format API token authenticated, as the
/// [`UsageCounter`] records it: what `/api`'s usage layer records for the rest.
pub struct CountedRequest {
    /// The token the request authenticated with ([`seen`]).
    pub token_id: Uuid,
    /// The response's status.
    pub status: u16,
    /// The client's address and user agent, read off the request.
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    /// The route template the request is counted under.
    pub route: &'static str,
}

/// Counts a request against the API token it used, and marks the response
/// with the token for the request span. One production implementation,
/// `oxy-server`'s `AuthnUsageCounter`, over `oxy-authn`'s usage accumulator.
pub trait UsageCounter: Send + Sync {
    /// Record `request`; `response` is its response's extensions.
    fn count(&self, request: CountedRequest, response: &mut http::Extensions);
}

/// Counts one request against the **new-format API token** it used — personal,
/// service-account, `ci` or sandbox agent — on the paths that authenticate
/// inline and so sit outside `/api`'s usage layer: `/fn`, `/logs` and
/// `/invocations`. What is recorded is what that layer records — the token id,
/// the response status, the client address and user agent, and the route
/// template — and the token id is put on the response for the request span.
///
/// Free for everyone else, and cheap for the token: whether to count is read
/// off the presented prefix (`presents_api_token`, one header look and no
/// database read), the token's id is the one authentication resolved anyway,
/// and the sample goes to the in-memory accumulator the `/api` layer feeds. A
/// session, an anonymous request and a legacy key present no such prefix and
/// run their handler exactly as before — the serving chain stays fully cached
/// for them, and a legacy key is counted here no more than it ever was.
pub struct UsageProbe {
    /// The client's address and user agent when the request presents an API
    /// token; `None` when there is nothing to count.
    asked: Option<(Option<String>, Option<String>)>,
    counter: Arc<dyn UsageCounter>,
}

impl UsageProbe {
    pub fn of(headers: &http::HeaderMap, counter: Arc<dyn UsageCounter>) -> Self {
        Self {
            asked: oxy_shared::token_shape::presents_api_token(headers).then(|| {
                (
                    oxy_shared::forwarded::client_ip(headers),
                    oxy_shared::forwarded::user_agent(headers),
                )
            }),
            counter,
        }
    }

    /// Run `handler`; count its response if the token authenticated.
    pub async fn counted<B, F>(self, route: &'static str, handler: F) -> http::Response<B>
    where
        F: Future<Output = http::Response<B>>,
    {
        let Some((ip, user_agent)) = self.asked else {
            return handler.await;
        };
        let (mut response, token_id) = counting(handler).await;
        let Some(token_id) = token_id else {
            return response;
        };
        let status = response.status().as_u16();
        self.counter.count(
            CountedRequest {
                token_id,
                status,
                ip,
                user_agent,
                route,
            },
            response.extensions_mut(),
        );
        response
    }
}
