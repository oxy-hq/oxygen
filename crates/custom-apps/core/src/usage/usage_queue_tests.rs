//! `usage_queue`'s unit tests, beside it so the module stays readable.

use super::*;

fn event(n: usize) -> UsageJob {
    UsageJob::Event(Box::new(EventJob {
        app_id: Uuid::nil(),
        user_id: Uuid::nil(),
        user_email: String::new(),
        session_id: Uuid::nil(),
        event_name: format!("oxy-test-{n}"),
        payload: serde_json::json!({}),
        environment: "production".into(),
        occurred_at: chrono::Utc::now().fixed_offset(),
    }))
}

fn name(job: &UsageJob) -> &str {
    match job {
        UsageJob::Event(e) => &e.event_name,
        UsageJob::Mirror(m) | UsageJob::Unwritten(m) => &m.event_name,
        UsageJob::View(_) => "view",
    }
}

/// A mirror that does not fit is an Airhouse copy lost, counted as an
/// Airhouse failure; the queue's own shed count is for rows Postgres lost.
#[test]
fn a_full_queue_counts_a_dropped_mirror_as_an_airhouse_failure() {
    let q = Queue::with_capacity(1);
    assert!(q.push(event(0)));
    let before = airhouse_sink::failed_total();
    let mirror = UsageJob::Mirror(Box::new(custom_app_event::Model {
        id: Uuid::nil(),
        app_id: Uuid::nil(),
        user_id: Uuid::nil(),
        user_email: String::new(),
        session_id: Uuid::nil(),
        event_name: "export-clicked".into(),
        payload: serde_json::json!({}),
        occurred_at: chrono::Utc::now().fixed_offset(),
        environment: "production".into(),
    }));
    assert!(!q.push(mirror));
    assert_eq!(q.dropped.load(Ordering::Relaxed), 0);
    assert_eq!(airhouse_sink::failed_total(), before + 1);
}

/// A sink that is not enabled: the deployment has no Airhouse.
struct Disabled;

#[async_trait::async_trait]
impl UsageSink for Disabled {
    fn enabled(&self) -> bool {
        false
    }

    async fn append(
        &self,
        _db: &DatabaseConnection,
        _workspace_id: Uuid,
        _facts: &[UsageFact],
    ) -> Result<(), airhouse_sink::SinkError> {
        unreachable!("a disabled sink is never appended to")
    }
}

/// A platform database that refuses every connect.
struct NoDatabase;

impl entity::platform_db::PlatformDb for NoDatabase {
    type Error = oxy_shared::errors::OxyError;

    fn connect(&self) -> entity::platform_db::ConnectFuture<'_, Self::Error> {
        Box::pin(std::future::ready(Err(Self::Error::from(
            "no database in usage-queue unit tests".to_string(),
        ))))
    }

    fn master_key_text_for_signing(&self) -> Option<String> {
        None
    }

    fn seal(&self, _plaintext: &[u8]) -> Result<Vec<u8>, Self::Error> {
        Err(Self::Error::from("no master key".to_string()))
    }

    fn open(&self, _sealed: &[u8]) -> Result<Vec<u8>, Self::Error> {
        Err(Self::Error::from("no master key".to_string()))
    }

    fn seal_bound(&self, plaintext: &[u8], _aad: &[u8]) -> Result<Vec<u8>, Self::Error> {
        self.seal(plaintext)
    }

    fn open_bound(&self, sealed: &[u8], _aad: &[u8]) -> Result<Vec<u8>, Self::Error> {
        self.open(sealed)
    }
}

/// A mirror writes no view, so no role is ever asked for.
struct NoRoles;

#[async_trait::async_trait]
impl ViewRoles for NoRoles {
    async fn view_roles(
        &self,
        _: &DatabaseConnection,
        _: &entity::apps::Model,
        _: &oxy_authz::Caller,
    ) -> (Option<String>, Option<String>) {
        (None, None)
    }
}

/// `mirror_event` queues whatever the sink; a drain with no enabled sink
/// drops the mirrors, and that is not an Airhouse failure.
#[tokio::test]
async fn a_disabled_sink_drops_mirrors_without_counting_failures() {
    let platform: PlatformDatabase = Arc::new(NoDatabase);
    let sink: Arc<dyn UsageSink> = Arc::new(Disabled);
    let before = airhouse_sink::failed_total();
    let mirror = UsageJob::Mirror(Box::new(custom_app_event::Model {
        id: Uuid::nil(),
        app_id: Uuid::nil(),
        user_id: Uuid::nil(),
        user_email: String::new(),
        session_id: Uuid::nil(),
        event_name: "export-clicked".into(),
        payload: serde_json::json!({}),
        occurred_at: chrono::Utc::now().fixed_offset(),
        environment: "production".into(),
    }));
    write_batch(vec![mirror], (&platform, &sink, &NoRoles)).await;
    assert_eq!(airhouse_sink::failed_total(), before);
}

/// Where the sink is not enabled, `mirror_event` queues nothing, so a
/// mirror never takes a slot a view or an event needs and a full queue
/// never counts one as an Airhouse failure. nextest runs each test in its
/// own process, so the process queue starts empty here.
#[test]
fn a_disabled_sink_queues_no_mirror() {
    let before = airhouse_sink::failed_total();
    airhouse_sink::mirror_event(
        custom_app_event::Model {
            id: Uuid::nil(),
            app_id: Uuid::nil(),
            user_id: Uuid::nil(),
            user_email: String::new(),
            session_id: Uuid::nil(),
            event_name: "export-clicked".into(),
            payload: serde_json::json!({}),
            occurred_at: chrono::Utc::now().fixed_offset(),
            environment: "production".into(),
        },
        &Disabled,
    );
    assert_eq!(
        QUEUE.tx.capacity(),
        QUEUE.tx.max_capacity(),
        "nothing queued"
    );
    assert_eq!(airhouse_sink::failed_total(), before);
}

/// The contract the request path relies on: a full queue refuses the job
/// immediately and counts it. `push` is synchronous, so "did not block" is
/// "returned at all" — a blocking send would hang this test.
#[test]
fn a_full_queue_drops_and_counts_instead_of_blocking() {
    let q = Queue::with_capacity(2);
    assert!(q.push(event(0)));
    assert!(q.push(event(1)));
    assert!(!q.push(event(2)));
    assert!(!q.push(event(3)));
    assert_eq!(q.dropped.load(Ordering::Relaxed), 2);
}

/// Shedding the overflow must keep the oldest rows, in order — the queue
/// drops new work, it does not reorder or evict what it already accepted.
#[tokio::test]
async fn a_drain_round_takes_accepted_jobs_in_order_and_frees_room() {
    let q = Queue::with_capacity(3);
    for i in 0..5 {
        q.push(event(i));
    }
    let mut rx = q.rx.lock().await;
    let batch = take_batch(&mut rx);
    let names: Vec<_> = batch.iter().map(name).collect();
    assert_eq!(names, ["oxy-test-0", "oxy-test-1", "oxy-test-2"]);
    drop(rx);
    assert!(q.push(event(9)), "a drained queue accepts work again");
}

#[tokio::test]
async fn a_round_is_capped_at_the_batch_size() {
    let q = Queue::with_capacity(BATCH_MAX * 2);
    for i in 0..BATCH_MAX + 10 {
        q.push(event(i));
    }
    let mut rx = q.rx.lock().await;
    assert_eq!(take_batch(&mut rx).len(), BATCH_MAX);
    assert_eq!(take_batch(&mut rx).len(), 10);
    assert!(take_batch(&mut rx).is_empty());
}

/// A producer reaching a batch's worth wakes the drain rather than leaving
/// it to the tick.
#[tokio::test]
async fn reaching_a_batch_wakes_the_drain() {
    let q = Queue::with_capacity(BATCH_MAX * 2);
    for i in 0..BATCH_MAX {
        q.push(event(i));
    }
    tokio::time::timeout(Duration::from_millis(200), q.wake.notified())
        .await
        .expect("the BATCH_MAX-th push must notify");
}
