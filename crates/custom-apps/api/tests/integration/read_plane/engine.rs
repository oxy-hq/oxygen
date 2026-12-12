//! The process's cache against a model of the data it caches: whatever the
//! order of reads, writes and runs racing writes, a cached answer is the
//! answer an uncached run would give at that moment.

use std::time::{Duration, Instant};

use axum::body::Bytes;
use oxy_server::custom_apps_functions_door::custom_apps_functions::read_plane::{
    self as plane, Flight, FnCacheEntry, FnCacheKey, body_digest,
};
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, ReadSet, RelationKey, Scope,
};
use uuid::Uuid;

const TABLES: [&str; 4] = ["a", "b", "c", "d"];
/// What each function reads, by table index: the last reads nothing.
const FUNCTIONS: [&[usize]; 5] = [&[0], &[0, 1], &[2], &[1, 2, 3], &[]];
const VIEWERS: u8 = 2;

/// A seeded xorshift: the same seed walks the same interleaving.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn relation(table: usize) -> RelationKey {
    RelationKey::new(
        Plane::Oltp,
        "production",
        Some("app_x"),
        Some(TABLES[table]),
    )
}

/// The data: a version per table, bumped by every write.
struct Model {
    project: Uuid,
    app: Uuid,
    build: Uuid,
    versions: [u64; 4],
}

impl Model {
    fn new() -> Self {
        Self {
            project: Uuid::new_v4(),
            app: Uuid::new_v4(),
            build: Uuid::new_v4(),
            versions: [0; 4],
        }
    }

    /// What a run of `function` answers `viewer` now: their id and the
    /// version of every table it reads.
    fn answer(&self, function: usize, viewer: u8) -> String {
        let read: Vec<String> = FUNCTIONS[function]
            .iter()
            .map(|t| self.versions[*t].to_string())
            .collect();
        format!("{{\"viewer\":{viewer},\"read\":\"{}\"}}", read.join(","))
    }

    fn key(&self, function: usize, viewer: u8) -> FnCacheKey {
        FnCacheKey {
            project_id: self.project,
            app_id: self.app,
            env: "production".into(),
            pin_scope: String::new(),
            build_id: self.build,
            function: format!("f{function}"),
            viewer: [viewer; 32],
            body: body_digest(b"{}"),
        }
    }

    /// One write, applied to the data and then to the cache as the fan-out
    /// would: a table, the whole schema (a wildcard) or the project.
    fn write(&mut self, rng: &mut Rng) -> Invalidation {
        let scope = match rng.below(10) {
            0 => {
                self.versions.iter_mut().for_each(|v| *v += 1);
                Scope::Project
            }
            1 => {
                self.versions.iter_mut().for_each(|v| *v += 1);
                Scope::Relations(vec![RelationKey::new(
                    Plane::Oltp,
                    "production",
                    Some("app_x"),
                    None,
                )])
            }
            _ => {
                let table = rng.below(TABLES.len() as u64) as usize;
                self.versions[table] += 1;
                Scope::Relations(vec![relation(table)])
            }
        };
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id: self.project,
            source: "function".into(),
            scope,
        }
    }
}

fn entry(body: String, function: usize) -> FnCacheEntry {
    let now = Instant::now();
    FnCacheEntry {
        body: Bytes::from(body),
        http_status: 200,
        etag: "\"model\"".into(),
        read_set: ReadSet {
            relations: FUNCTIONS[function].iter().map(|t| relation(*t)).collect(),
            ..ReadSet::default()
        },
        stored_at: now,
        expires_at: now + Duration::from_secs(600),
    }
}

/// What one walk saw: lookups the cache answered, and runs it refused to keep.
#[derive(Default)]
struct Seen {
    hits: usize,
    refused: usize,
}

/// One walk of the model under `seed`.
struct Walk {
    seed: u64,
    rng: Rng,
    model: Model,
}

impl Walk {
    /// One call: a hit must equal what a run would answer now; a miss runs,
    /// a write may land before it stores, and a run that raced a write it
    /// read must not be kept.
    async fn call(&mut self, seen: &mut Seen) {
        let seed = self.seed;
        let function = self.rng.below(FUNCTIONS.len() as u64) as usize;
        let viewer = self.rng.below(u64::from(VIEWERS)) as u8;
        let key = self.model.key(function, viewer);
        let guard = match plane::begin(&key).await {
            Flight::Hit(cached) => {
                seen.hits += 1;
                assert_eq!(
                    String::from_utf8_lossy(&cached.body),
                    self.model.answer(function, viewer),
                    "seed {seed:#x}: f{function} for viewer {viewer} answered stale"
                );
                return;
            }
            Flight::Lead(guard) => guard,
            Flight::Run => panic!("no other caller leads this key"),
        };
        let answer = self.model.answer(function, viewer);
        if self.rng.below(4) == 0 {
            let write = self.model.write(&mut self.rng);
            plane::apply(&write);
        }
        let stale = answer != self.model.answer(function, viewer);
        plane::put(guard, entry(answer, function));
        if stale {
            seen.refused += 1;
            assert!(
                plane::peek(&key).is_none(),
                "seed {seed:#x}: a run that raced a write it read was kept"
            );
        }
    }

    /// Between calls: a write here, a write in another project, a lake sweep
    /// (this model reads no lake, so what it stored stays), or a reset.
    fn churn(&mut self) {
        let invalidation = match self.rng.below(20) {
            0..=3 => self.model.write(&mut self.rng),
            4 => Invalidation {
                v: INVALIDATION_VERSION,
                project_id: Uuid::new_v4(),
                source: "function".into(),
                scope: Scope::Project,
            },
            5 => Invalidation {
                v: INVALIDATION_VERSION,
                project_id: self.model.project,
                source: "lake_sweep".into(),
                scope: Scope::Lake {
                    since: 0,
                    newest: 1,
                    changed: None,
                },
            },
            6 if self.rng.below(10) == 0 => return plane::reset(),
            _ => return,
        };
        plane::apply(&invalidation);
    }
}

/// The differential: random interleavings of reads, writes, runs that race
/// a write, writes elsewhere and resets. Every hit equals the uncached
/// answer, and a run that raced a write it read is never kept.
#[tokio::test]
async fn a_cached_answer_always_equals_the_uncached_one() {
    let mut seen = Seen::default();
    for seed in [0x9e37_79b9_7f4a_7c15_u64, 7, 0xdead_beef] {
        let mut walk = Walk {
            seed,
            rng: Rng(seed),
            model: Model::new(),
        };
        for _ in 0..3000 {
            walk.call(&mut seen).await;
            walk.churn();
        }
    }
    let Seen { hits, refused } = seen;
    assert!(hits > 1000, "the cache answered: {hits} hits");
    assert!(refused > 0, "some runs raced a write: {refused} refused");
}

/// Rule 12, alone: a run that began before a write to what it read stores
/// nothing; a write to something else does not stop it.
#[tokio::test]
async fn a_put_that_raced_a_write_is_refused() {
    let model = Model::new();
    let reads_a = model.key(0, 0);
    let Flight::Lead(guard) = plane::begin(&reads_a).await else {
        panic!("the first caller leads");
    };
    plane::apply(&Invalidation {
        v: INVALIDATION_VERSION,
        project_id: model.project,
        source: "function".into(),
        scope: Scope::Relations(vec![relation(0)]),
    });
    plane::put(guard, entry("{}".into(), 0));
    assert!(plane::peek(&reads_a).is_none());

    let reads_c = model.key(2, 0);
    let Flight::Lead(guard) = plane::begin(&reads_c).await else {
        panic!("the first caller leads");
    };
    plane::apply(&Invalidation {
        v: INVALIDATION_VERSION,
        project_id: model.project,
        source: "function".into(),
        scope: Scope::Relations(vec![relation(0)]),
    });
    plane::put(guard, entry("{}".into(), 2));
    assert!(plane::peek(&reads_c).is_some());
}

/// Every part of the key keeps a result to its own callers: another user or
/// a changed role (the viewer digest), another environment or staging pin,
/// an install sharing the build, another project, body or build.
#[tokio::test]
async fn a_result_never_answers_another_key() {
    let model = Model::new();
    let base = model.key(0, 0);
    plane::put(plane::lead(&base), entry(model.answer(0, 0), 0));
    assert!(matches!(plane::begin(&base).await, Flight::Hit(_)));
    let others = [
        (
            "another viewer",
            FnCacheKey {
                viewer: [9; 32],
                ..base.clone()
            },
        ),
        (
            "staging",
            FnCacheKey {
                env: "staging".into(),
                ..base.clone()
            },
        ),
        (
            "a staging pin",
            FnCacheKey {
                pin_scope: oxy_shared::pin_scope::scope_for(Some(Uuid::new_v4())),
                ..base.clone()
            },
        ),
        (
            "an install sharing the build",
            FnCacheKey {
                app_id: Uuid::new_v4(),
                ..base.clone()
            },
        ),
        (
            "another project",
            FnCacheKey {
                project_id: Uuid::new_v4(),
                ..base.clone()
            },
        ),
        (
            "another body",
            FnCacheKey {
                body: body_digest(b"{\"page\":2}"),
                ..base.clone()
            },
        ),
        (
            "another build",
            FnCacheKey {
                build_id: Uuid::new_v4(),
                ..base.clone()
            },
        ),
    ];
    for (what, key) in others {
        assert!(
            matches!(plane::begin(&key).await, Flight::Lead(_)),
            "{what} must miss"
        );
    }
}

/// Observe mode keeps the etag and never a body, and what it keeps never
/// answers a lookup.
#[tokio::test]
async fn an_observed_result_is_compared_never_answered() {
    let model = Model::new();
    let key = model.key(1, 1);
    plane::put_etag(plane::lead(&key), entry(model.answer(1, 1), 1));
    let kept = plane::peek(&key).expect("the etag is kept");
    assert!(kept.body.is_empty());
    assert!(matches!(plane::begin(&key).await, Flight::Lead(_)));
}

/// Serving waits for the fan-out's listener, and attaching starts empty:
/// nothing stored while no invalidation could arrive is answered.
#[tokio::test]
async fn serving_waits_for_the_listener() {
    assert!(
        !plane::serving_allowed(),
        "observe at most until a listener attaches"
    );
    let model = Model::new();
    let key = model.key(0, 0);
    plane::put(plane::lead(&key), entry(model.answer(0, 0), 0));
    plane::set_listener_attached(true);
    assert!(plane::serving_allowed());
    assert!(plane::peek(&key).is_none());
    plane::set_listener_attached(false);
    assert!(!plane::serving_allowed());
}
