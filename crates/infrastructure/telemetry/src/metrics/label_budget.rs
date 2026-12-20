//! The per-process budget on the app and function labels of the
//! `oxy.custom_app.*` series, how much of it is spent, and the SDK limit that
//! has to sit above it.
//!
//! Spending the budget used to be silent: past it a new app's series fold to
//! `oxy_app="__other__"` and nothing said so. Prod outgrew the first sizing
//! without anyone knowing (see [`MAX_LABELLED_APPS`]). Two things make it
//! visible now: the `oxy.custom_app.label_budget.{used,limit}` gauges, by
//! `axis`, and one `warn!` the first time each axis folds.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;

use super::instruments::ObservableHandle;

/// The label a custom-app series carries in place of an app or function
/// identifier once this process has spent its label budget. Deliberately not
/// empty: an empty label value is indistinguishable from an absent one in
/// Prometheus, and "we folded this" should be visible rather than inferred.
///
/// It should be rare. If it appears, the estate has outgrown
/// [`MAX_LABELLED_APPS`] or [`MAX_LABELLED_FUNCTIONS`] within one process
/// lifetime: `oxy.custom_app.label_budget.used` reads the limit, and one
/// warning names the axis.
pub const APP_LABEL_OTHER: &str = "__other__";

/// The most distinct apps one process labels by id; the rest fold to
/// [`APP_LABEL_OTHER`].
///
/// A built-in default rather than a setting, deliberately. This replaced an
/// `OXY_METRICS_APP_WATCHLIST` env var that had to hold a hand-maintained list
/// of app UUIDs per environment — the kind of knob that makes operations hard
/// and was unset everywhere, so in practice every app folded and the per-app
/// and per-function panels were permanently empty.
///
/// First-come: an app is admitted the first time it records, and a process
/// restarts on every deploy, so what the budget has to cover is the apps that
/// see traffic within one process lifetime. It was sized at 64 on 2026-09-24,
/// when 36 apps had traffic over 7 days; **prod outgrew it**: on 2026-12-20 its
/// VictoriaMetrics showed 79 labelled apps across pods and 27% of the last 7
/// days' custom-app requests recorded as `oxy_app="__other__"`. 256 leaves room
/// for the estate to roughly triple without letting the axis scale with it.
/// Ids, not slugs, because that is what the recording sites hold. The worst
/// case the two budgets allow is pinned by
/// `the_label_budget_bounds_series_per_process`.
pub const MAX_LABELLED_APPS: usize = 256;

/// The most distinct `(app, function)` pairs one process labels by function
/// name; past it the function axis folds to [`APP_LABEL_OTHER`] while the app
/// keeps its id.
///
/// Budgeted per pair, not per name: two apps each exporting `handler` are two
/// sets of series. Function names are author-chosen, which is why this axis —
/// not the app axis — is the one that could otherwise run away. It was 128,
/// sized from 95 distinct pairs over 7 days on 2026-09-24 (60 in the two
/// store-ops apps alone), and is raised with the app budget, to 512.
pub const MAX_LABELLED_FUNCTIONS: usize = 512;

/// An allowance, not a count, of the HTTP statuses one `(app, kind)` records:
/// prod showed about 4 over 14 days.
pub(super) const REQUEST_STATUSES: usize = 8;
/// `success | error | timeout | cancelled | shed` — every outcome a function
/// run records (`shed` is an unadmitted run).
pub(super) const FUNCTION_OUTCOMES: usize = 5;
/// Org is on every series and no budget bounds it. It does not multiply a
/// labelled app (an app has one org), but a FOLDED app becomes
/// `(org, __other__)`, so the fold bucket fans out per org. 6 today.
pub(super) const ORGS: usize = 16;

/// Attribute sets one request instrument can hold: `(org, app, kind, status)`,
/// every labelled app plus one fold bucket per org, `kind` being `html|asset`.
const REQUEST_SETS: usize = 2 * REQUEST_STATUSES * (MAX_LABELLED_APPS + ORGS);
/// Attribute sets one function instrument can hold: `(org, app, function,
/// outcome)`, every labelled pair, plus one `__other__` function slot per
/// labelled app, plus one function-less slot per org for apps that folded.
const FUNCTION_SETS: usize =
    FUNCTION_OUTCOMES * (MAX_LABELLED_FUNCTIONS + MAX_LABELLED_APPS + ORGS);

/// The SDK's cap on attribute sets per instrument for the `oxy.custom_app.*`
/// instruments, which would otherwise be its default 2,000. Past a cap the SDK
/// folds every new set into one `otel.metric.overflow` series that carries no
/// org, which loses attribution, not just detail; 2,000 was reached with room
/// to spare at 64 apps and is far below what 256 apps need. The worst case of
/// any one of them is the larger of [`REQUEST_SETS`] (272 x 16 = 4,352) and
/// [`FUNCTION_SETS`] (5 x 784 = 3,920), so the limit is that: the SDK's overflow
/// is a backstop that stays above our own budget.
pub const CUSTOM_APP_CARDINALITY_LIMIT: usize = if REQUEST_SETS > FUNCTION_SETS {
    REQUEST_SETS
} else {
    FUNCTION_SETS
};

/// The instruments the raised limit applies to: the whole `oxy.custom_app.`
/// family, so a new one in it cannot be left on the SDK default.
pub(super) fn cardinality_view(
    instrument: &opentelemetry_sdk::metrics::Instrument,
) -> Option<opentelemetry_sdk::metrics::Stream> {
    if !instrument.name().starts_with("oxy.custom_app.") {
        return None;
    }
    opentelemetry_sdk::metrics::Stream::builder()
        .with_cardinality_limit(CUSTOM_APP_CARDINALITY_LIMIT)
        .build()
        .ok()
}

/// A first-come, fixed-size set of label values.
///
/// Values already admitted are always admitted again, so a label never flips
/// between its own value and [`APP_LABEL_OTHER`] within one process; only a
/// value first seen after the budget is spent folds.
pub(super) struct LabelBudget {
    axis: &'static str,
    cap: usize,
    admitted: RwLock<BTreeSet<String>>,
    /// Set by the first fold, which is the one that warns.
    folded: AtomicBool,
}

impl LabelBudget {
    pub(super) const fn new(axis: &'static str, cap: usize) -> Self {
        Self {
            axis,
            cap,
            admitted: RwLock::new(BTreeSet::new()),
            folded: AtomicBool::new(false),
        }
    }

    /// How many values are admitted.
    pub(super) fn used(&self) -> usize {
        self.admitted
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Say, once per process, that this axis has started folding.
    fn fold(&self, value: &str) -> bool {
        if !self.folded.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                axis = self.axis,
                limit = self.cap,
                first_folded = value,
                "custom-app metric label budget is spent: new {} series now fold to \
                 `{APP_LABEL_OTHER}` until this process restarts; raise the budget \
                 (oxy_telemetry metrics label_budget)",
                self.axis
            );
        }
        false
    }

    pub(super) fn admit(&self, value: &str) -> bool {
        // A poisoned lock only means another thread panicked mid-insert; the
        // set is still a valid set, and a metric label is no reason to spread
        // that panic into a request path.
        {
            let admitted = self.admitted.read().unwrap_or_else(|e| e.into_inner());
            if admitted.contains(value) {
                return true;
            }
            // Full: answer from the shared lock. Without this, every request
            // for a folded app would take the exclusive lock just to be told
            // no — and a waiting writer blocks new readers, so a folded app's
            // asset burst would stall the admitted apps' requests too.
            if admitted.len() >= self.cap {
                drop(admitted);
                return self.fold(value);
            }
        }
        let mut admitted = self.admitted.write().unwrap_or_else(|e| e.into_inner());
        if admitted.contains(value) {
            return true; // admitted by another thread between the two locks
        }
        if admitted.len() >= self.cap {
            drop(admitted);
            return self.fold(value);
        }
        admitted.insert(value.to_owned());
        true
    }
}

static LABELLED_APPS: LabelBudget = LabelBudget::new("app", MAX_LABELLED_APPS);
static LABELLED_FUNCTIONS: LabelBudget = LabelBudget::new("function", MAX_LABELLED_FUNCTIONS);

/// The value a custom-app series carries for the app axis: the app's own
/// **id**, until this process has labelled [`MAX_LABELLED_APPS`] distinct apps,
/// and [`APP_LABEL_OTHER`] for any app first seen after that.
///
/// Within one process, serve-plane requests and function invocations share the
/// one budget. That is a per-process property only: asset requests record on
/// the serve fleet, route-mode invocations on the ide, and task-queued ones on
/// whichever of the worker or the ide claimed them — each with its own budget. Below the cap — the normal state —
/// every process labels every app, so the distinction only shows under
/// overflow, when an app can be labelled on one pod and folded on another.
pub fn app_label(app_id: &str) -> Cow<'static, str> {
    if LABELLED_APPS.admit(app_id) {
        Cow::Owned(app_id.to_owned())
    } else {
        Cow::Borrowed(APP_LABEL_OTHER)
    }
}

/// The value a function series carries for the function axis, for an app that
/// is itself labelled: the function's name, until this process has labelled
/// [`MAX_LABELLED_FUNCTIONS`] distinct `(app, function)` pairs, and
/// [`APP_LABEL_OTHER`] after that.
pub fn function_label(app_id: &str, function: &str) -> Cow<'static, str> {
    if LABELLED_FUNCTIONS.admit(&function_key(app_id, function)) {
        Cow::Owned(function.to_owned())
    } else {
        Cow::Borrowed(APP_LABEL_OTHER)
    }
}

/// The budget key for one `(app, function)` pair. The separator is a control
/// character no app id or function name contains, so two different pairs can
/// never produce the same key.
pub(super) fn function_key(app_id: &str, function: &str) -> String {
    format!("{app_id}\u{1f}{function}")
}

/// What each axis has spent: `(axis, used, limit)`.
fn spent() -> [(&'static str, usize, usize); 2] {
    [
        (LABELLED_APPS.axis, LABELLED_APPS.used(), LABELLED_APPS.cap),
        (
            LABELLED_FUNCTIONS.axis,
            LABELLED_FUNCTIONS.used(),
            LABELLED_FUNCTIONS.cap,
        ),
    ]
}

/// The budget's gauges: how much of each axis is spent and what it can spend,
/// so "used = limit" is an alert and a fold is never a surprise.
pub(super) fn observables(meter: &Meter) -> Vec<ObservableHandle> {
    vec![
        ObservableHandle::U64(
            meter
                .u64_observable_gauge("oxy.custom_app.label_budget.used")
                .with_description(
                    "Distinct app or function labels this process has admitted, by axis. At \
                     the limit, every new app or function folds to __other__ until restart. \
                     Per-process: take max across replicas, never sum.",
                )
                .with_unit("{label}")
                .with_callback(|observer| {
                    for (axis, used, _) in spent() {
                        observer.observe(used as u64, &[KeyValue::new("axis", axis)]);
                    }
                })
                .build(),
        ),
        ObservableHandle::U64(
            meter
                .u64_observable_gauge("oxy.custom_app.label_budget.limit")
                .with_description(
                    "The label budget of each axis (app, function): the denominator of \
                     oxy.custom_app.label_budget.used.",
                )
                .with_unit("{label}")
                .with_callback(|observer| {
                    for (axis, _, limit) in spent() {
                        observer.observe(limit as u64, &[KeyValue::new("axis", axis)]);
                    }
                })
                .build(),
        ),
    ]
}

#[cfg(test)]
#[path = "label_budget_tests.rs"]
mod tests;
