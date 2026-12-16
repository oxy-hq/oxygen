//! A circuit breaker per host for outbound calls.
//!
//! A [`Deadline`](crate::Deadline) bounds one call to a host that stopped
//! answering; it does not stop the next call from waiting it out again. While a
//! provider is down, every request to it holds a connection and whatever awaits
//! it (a request handler, a worker slot) for the whole deadline. The breaker
//! turns that into an immediate refusal once the host has shown it is down:
//!
//! - **Closed** (the normal state): every call goes. A call that ends with no
//!   answer, a connection failure or a timeout, counts against the host; any
//!   answer at all, 5xx included, clears the count. A host that answers is not
//!   holding anyone's slot, and its status is the caller's to judge.
//! - **Open**: after [`FAILURES_TO_OPEN`] such failures in a row, calls are
//!   refused for [`OPEN_FOR`] with [`SendError::Open`], without a connection.
//! - **Probing**: when that time is up, one call goes through as a trial; the
//!   others are still refused. Its answer closes the breaker, its failure opens
//!   it again. A trial that never reports (the caller dropped it) is replaced by
//!   another after [`OPEN_FOR`], so a lost trial cannot hold the breaker.
//!
//! **What it is keyed on.** A host and port, so one failing provider does not
//! stop calls to the rest. For a host a customer chose (`ctx.fetch`, a Web Push
//! endpoint), the key also names the tenant
//! ([`SendGuarded::send_guarded_for`]): otherwise one app's slow endpoint on a
//! shared host would cut that host off for every other app. The same holds for
//! a vendor host every tenant calls with its own credentials (Toast).
//!
//! **Each budget apart.** Only failing hosts are tracked, and each budget is
//! bounded on its own:
//!
//! - the platform's fixed providers ([`SendGuarded::send_guarded`],
//!   [`MAX_SHARED_HOSTS`]): hosts written in our code, never in a request;
//! - hosts a customer configured where no tenant id is in reach, such as a
//!   model endpoint's base URL ([`SendGuarded::send_guarded_configured`],
//!   [`MAX_CONFIGURED_HOSTS`]);
//! - each tenant's ([`MAX_HOSTS_PER_TENANT`], for up to [`MAX_TENANTS`]
//!   tenants).
//!
//! A host a user or customer can choose never goes in the platform's table, so
//! pointing many of them at dead hosts can never leave a real provider outage
//! without a breaker. A full table is swept for ended refusals at most once per
//! refusal it holds, not on every failure.
//!
//! **Where it applies.** At the request, through [`SendGuarded`], because
//! reqwest offers no hook around a request, and its connector hook is handed a
//! destination it does not let us read. A request sent with plain `.send()`
//! skips the breaker; the guard test in `breaker_guard_tests.rs` holds the
//! sends that still do to a list that only shrinks.
//!
//! The state is per process: each pod learns on its own that a host is down,
//! after [`FAILURES_TO_OPEN`] of its own calls.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Calls in a row that end with no answer before a host's breaker opens.
/// Five: one failure is noise, and a provider that drops five in a row is not
/// answering anyone.
pub const FAILURES_TO_OPEN: u32 = 5;

/// How long an open breaker refuses calls before letting one through as a
/// trial. Long enough that a down provider costs each caller nothing, short
/// enough that a recovered one is back within half a minute.
pub const OPEN_FOR: Duration = Duration::from_secs(30);

/// Failing hosts tracked at once for the platform's fixed providers: the
/// built-in model APIs, GitHub, Slack, APNs and FCM. Only a host our code names
/// counts against it, never one a user or customer chose (those go to
/// [`MAX_CONFIGURED_HOSTS`] or a tenant's table), so no caller can fill it and
/// leave a real provider outage without a breaker.
const MAX_SHARED_HOSTS: usize = 1_000;

/// Failing hosts tracked at once among those a customer configured where no
/// tenant id is in reach (a model endpoint's base URL). Filling it leaves
/// those hosts as they were before the breaker, and touches no other budget.
const MAX_CONFIGURED_HOSTS: usize = 1_000;

/// Failing hosts tracked at once for one tenant. An app that points
/// `ctx.fetch` at many dead hosts fills only its own table.
const MAX_HOSTS_PER_TENANT: usize = 50;

/// Tenants tracked at once. A tenant is an id the server resolved (an app, a
/// signed-in user), not something a caller can mint, so this is reached only
/// when that many apps or users are failing at the same time.
const MAX_TENANTS: usize = 1_000;

/// A call refused or failed by [`SendGuarded`].
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The host's breaker is open: nothing was sent.
    #[error(
        "{host} is not answering, so calls to it are paused for {}s (circuit breaker)",
        retry_after.as_secs().max(1)
    )]
    Open {
        /// The host and port, without the tenant.
        host: String,
        /// When the next trial call may go.
        retry_after: Duration,
    },
    /// The request was sent and failed, as `.send()` would have.
    #[error(transparent)]
    Request(#[from] reqwest::Error),
}

impl SendError {
    /// The breaker refused the call; nothing was sent.
    pub fn is_open(&self) -> bool {
        matches!(self, SendError::Open { .. })
    }

    /// The request was sent and timed out.
    pub fn is_timeout(&self) -> bool {
        matches!(self, SendError::Request(e) if e.is_timeout())
    }

    /// The request could not connect.
    pub fn is_connect(&self) -> bool {
        matches!(self, SendError::Request(e) if e.is_connect())
    }

    /// The error without the request's URL, which may carry a token (a push
    /// endpoint, a signed link). A refusal names only the host already.
    pub fn without_url(self) -> Self {
        match self {
            SendError::Request(e) => SendError::Request(e.without_url()),
            open @ SendError::Open { .. } => open,
        }
    }

    /// When the host's breaker lets a trial through, if it refused this call.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            SendError::Open { retry_after, .. } => Some(*retry_after),
            SendError::Request(_) => None,
        }
    }
}

/// `.send()` through the host's breaker. Implemented for
/// `reqwest::RequestBuilder`.
pub trait SendGuarded {
    /// Send through the breaker of the request's host. For a fixed provider
    /// every tenant shares, whose host our code names (a built-in LLM API,
    /// GitHub, APNs): never for a host from a request or a customer's config.
    fn send_guarded(self) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send;

    /// Send through the breaker of the request's host in the budget of hosts
    /// customers configured. For a host from a customer's config when no tenant
    /// id is in reach (a model endpoint's base URL), so many of them cannot
    /// crowd the fixed providers' breakers out.
    fn send_guarded_configured(
        self,
    ) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send;

    /// Send through a breaker of the request's host that belongs to `tenant`
    /// alone. For a host the tenant chose, so its failures stop only its own
    /// calls; and for a vendor's host every tenant shares (Toast's gateway),
    /// where one tenant's timeouts (a large report) must not pause the rest.
    fn send_guarded_for(
        self,
        tenant: impl std::fmt::Display,
    ) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send;
}

impl SendGuarded for reqwest::RequestBuilder {
    fn send_guarded(self) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send {
        breakers().send(Budget::Platform, self)
    }

    fn send_guarded_configured(
        self,
    ) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send {
        breakers().send(Budget::Configured, self)
    }

    fn send_guarded_for(
        self,
        tenant: impl std::fmt::Display,
    ) -> impl Future<Output = Result<reqwest::Response, SendError>> + Send {
        let tenant = tenant.to_string();
        async move { breakers().send(Budget::Tenant(&tenant), self).await }
    }
}

/// The process's breakers, one per key.
fn breakers() -> &'static Breakers {
    static BREAKERS: OnceLock<Breakers> = OnceLock::new();
    BREAKERS.get_or_init(|| Breakers::new(FAILURES_TO_OPEN, OPEN_FOR))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Closed { failures: u32 },
    Open { until: Instant },
    Probing { until: Instant },
}

/// How a sent call ended, for the breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Any response, whatever its status.
    Answered,
    /// No answer: a connection failure or a timeout.
    NoAnswer,
    /// Failed for a reason that says nothing about the host (a body that
    /// would not encode, a redirect loop): leaves the state as it is.
    Neither,
}

fn outcome(result: &Result<reqwest::Response, reqwest::Error>) -> Outcome {
    match result {
        Ok(_) => Outcome::Answered,
        Err(e) if e.is_connect() || e.is_timeout() => Outcome::NoAnswer,
        Err(_) => Outcome::Neither,
    }
}

/// Whose budget a breaker counts against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Budget<'a> {
    /// The platform's fixed providers.
    Platform,
    /// Hosts customers configured, with no tenant id in reach.
    Configured,
    /// One tenant's own.
    Tenant(&'a str),
}

/// The breakers of one budget.
struct Table {
    states: HashMap<String, State>,
    cap: usize,
    /// While full: the earliest instant any refusal in it ends. Nothing can
    /// be dropped before then, so a full table is not swept again until it.
    full_until: Option<Instant>,
}

impl Table {
    fn new(cap: usize) -> Self {
        Self {
            states: HashMap::new(),
            cap,
            full_until: None,
        }
    }

    /// Room for one more host, dropping breakers whose refusal has ended if
    /// the table is full. False when it is still full; the host is then not
    /// tracked, and its calls go through as if it had no breaker.
    fn has_room(&mut self, now: Instant) -> bool {
        if self.states.len() < self.cap {
            return true;
        }
        if self.full_until.is_some_and(|until| now < until) {
            return false;
        }
        self.states
            .retain(|_, state| refusing_until(*state).is_some_and(|until| now < until));
        self.full_until = if self.states.len() < self.cap {
            None
        } else {
            self.states
                .values()
                .filter_map(|s| refusing_until(*s))
                .min()
        };
        self.full_until.is_none()
    }
}

fn refusing_until(state: State) -> Option<Instant> {
    match state {
        State::Closed { .. } => None,
        State::Open { until } | State::Probing { until } => Some(until),
    }
}

/// Every breaker in the process, each budget apart.
struct Tables {
    shared: Table,
    configured: Table,
    tenants: HashMap<String, Table>,
}

impl Tables {
    fn table(&mut self, budget: Budget<'_>) -> Option<&mut Table> {
        match budget {
            Budget::Platform => Some(&mut self.shared),
            Budget::Configured => Some(&mut self.configured),
            Budget::Tenant(tenant) => self.tenants.get_mut(tenant),
        }
    }

    /// The budget's table; a tenant's is made if there is room for one more.
    fn table_or_new(&mut self, budget: Budget<'_>, now: Instant) -> Option<&mut Table> {
        let Budget::Tenant(tenant) = budget else {
            return self.table(budget);
        };
        if !self.tenants.contains_key(tenant) {
            if self.tenants.len() >= MAX_TENANTS {
                self.tenants.retain(|_, table| {
                    table
                        .states
                        .values()
                        .any(|s| refusing_until(*s).is_some_and(|until| now < until))
                });
            }
            if self.tenants.len() >= MAX_TENANTS {
                return None;
            }
            self.tenants
                .insert(tenant.to_owned(), Table::new(MAX_HOSTS_PER_TENANT));
        }
        self.tenants.get_mut(tenant)
    }
}

/// A set of breakers keyed by tenant and host.
pub(crate) struct Breakers {
    failures_to_open: u32,
    open_for: Duration,
    tables: Mutex<Tables>,
}

impl Breakers {
    pub(crate) fn new(failures_to_open: u32, open_for: Duration) -> Self {
        Self {
            failures_to_open,
            open_for,
            tables: Mutex::new(Tables {
                shared: Table::new(MAX_SHARED_HOSTS),
                configured: Table::new(MAX_CONFIGURED_HOSTS),
                tenants: HashMap::new(),
            }),
        }
    }

    fn tables(&self) -> std::sync::MutexGuard<'_, Tables> {
        // A panic while the tables are held leaves them consistent (every
        // update is a single insert or remove), so a poisoned lock is
        // recovered, not propagated to every later caller (rule R-R7).
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn send(
        &self,
        budget: Budget<'_>,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, SendError> {
        let (client, request) = request.build_split();
        let request = request?;
        let Some(host) = host_of(request.url()) else {
            return Ok(client.execute(request).await?);
        };
        if let Err(retry_after) = self.admit(budget, &host, Instant::now()) {
            return Err(SendError::Open { host, retry_after });
        }
        let result = client.execute(request).await;
        self.record(budget, &host, outcome(&result), Instant::now());
        Ok(result?)
    }

    /// Whether a call to `host` may go now, or how long until it may.
    fn admit(&self, budget: Budget<'_>, host: &str, now: Instant) -> Result<(), Duration> {
        let mut tables = self.tables();
        let Some(table) = tables.table(budget) else {
            return Ok(());
        };
        match table.states.get(host).copied() {
            None | Some(State::Closed { .. }) => Ok(()),
            Some(State::Open { until } | State::Probing { until }) if now < until => {
                Err(until - now)
            }
            Some(State::Open { .. } | State::Probing { .. }) => {
                // This call is the trial; the rest wait for its answer.
                table.states.insert(
                    host.to_owned(),
                    State::Probing {
                        until: now + self.open_for,
                    },
                );
                Ok(())
            }
        }
    }

    fn record(&self, budget: Budget<'_>, host: &str, outcome: Outcome, now: Instant) {
        let mut tables = self.tables();
        match outcome {
            Outcome::Neither => {}
            Outcome::Answered => {
                let Some(table) = tables.table(budget) else {
                    return;
                };
                if let Some(State::Open { .. } | State::Probing { .. }) = table.states.remove(host)
                {
                    let breaker = key_of(budget, host);
                    tracing::info!(%breaker, "outbound breaker closed: the host answers again");
                }
                if let Budget::Tenant(tenant) = budget
                    && tables
                        .tenants
                        .get(tenant)
                        .is_some_and(|t| t.states.is_empty())
                {
                    tables.tenants.remove(tenant);
                }
            }
            Outcome::NoAnswer => {
                let Some(table) = tables.table_or_new(budget, now) else {
                    return;
                };
                let before = table.states.get(host).copied();
                let next = self.after_no_answer(before, now, || key_of(budget, host));
                if before.is_none() && !table.has_room(now) {
                    return;
                }
                table.states.insert(host.to_owned(), next);
            }
        }
    }

    /// The state after a call with no answer, logging when it opens.
    fn after_no_answer(
        &self,
        before: Option<State>,
        now: Instant,
        breaker: impl Fn() -> String,
    ) -> State {
        let failures = match before {
            None => 1,
            Some(State::Closed { failures }) => failures + 1,
            Some(State::Open { .. } | State::Probing { .. }) => {
                return State::Open {
                    until: now + self.open_for,
                };
            }
        };
        if failures < self.failures_to_open {
            return State::Closed { failures };
        }
        tracing::warn!(
            breaker = %breaker(),
            failures,
            open_for_secs = self.open_for.as_secs(),
            "outbound breaker opened: the host is not answering"
        );
        State::Open {
            until: now + self.open_for,
        }
    }

    /// Hosts tracked in `budget`.
    #[cfg(test)]
    fn tracked(&self, budget: Budget<'_>) -> usize {
        self.tables()
            .table(budget)
            .map_or(0, |table| table.states.len())
    }

    #[cfg(test)]
    fn tenants(&self) -> usize {
        self.tables().tenants.len()
    }
}

/// `host:port` of a URL, or `None` for one with no host.
fn host_of(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

fn key_of(budget: Budget<'_>, host: &str) -> String {
    match budget {
        Budget::Platform => host.to_owned(),
        Budget::Configured => format!("configured/{host}"),
        Budget::Tenant(tenant) => format!("{tenant}/{host}"),
    }
}

#[cfg(test)]
#[path = "breaker_tests.rs"]
mod tests;
