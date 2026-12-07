//! Module randomness (review M3): a batched export draws through
//! `batch.random(row)`, one stream per row seeded from (run seed, export, t,
//! entity, scenario), so a row draws the same numbers whatever its candidate,
//! its place in the batch or how the run split its batches. Bare
//! `Math.random` is refused there; the loaders keep their per-call seed.

use oxy_surface_core::decision_seam::DecisionCallError;

use super::tests::{open, open_with};
use super::transport::{BatchBuilder, decode_columns};
use super::{DecisionIsolate, IsolateOpts};

/// Three draws per row, each its own column.
const DRAWS: &str = "export function draw(b) {
  const n = b.shape.rows;
  const out = { a: new Float64Array(n), b: new Float64Array(n), c: new Float64Array(n) };
  for (let r = 0; r < n; r++) {
    out.a[r] = b.random(r);
    out.b[r] = b.random(r);
    out.c[r] = b.random(r);
  }
  return { action: out };
}";

/// A batch of `candidates` × `scenarios` × `entities`, carrying its row keys.
fn keyed(t: f64, candidates: usize, scenarios: &[u32], entities: &[&str]) -> (String, Vec<u8>) {
    let entities: Vec<String> = entities.iter().map(|e| e.to_string()).collect();
    let rows = candidates * scenarios.len() * entities.len();
    let mut b = BatchBuilder::new(t, rows);
    b.shape("candidates", candidates.into())
        .shape("scenarios", scenarios.len().into())
        .shape("entities", entities.len().into())
        .keys(&entities, scenarios);
    b.finish()
}

/// Per row, its three draws.
fn draws(iso: &DecisionIsolate, input: (String, Vec<u8>)) -> Vec<[u64; 3]> {
    let (header, data) = iso
        .call("draw", input.0, input.1)
        .expect("the call succeeds");
    let cols = decode_columns(&header, &data).expect("the answer decodes");
    let col = |f: &str| cols.get("action", f).expect(f).to_vec();
    let (a, b, c) = (col("a"), col("b"), col("c"));
    for x in a.iter().chain(&b).chain(&c) {
        assert!((0.0..1.0).contains(x), "{x} is a uniform draw");
    }
    (0..a.len())
        .map(|r| [a[r].to_bits(), b[r].to_bits(), c[r].to_bits()])
        .collect()
}

#[test]
fn module_draws_are_identical_across_candidates() {
    let iso = open(DRAWS);
    let rows = draws(&iso, keyed(2.0, 3, &[4, 9], &["a", "b", "c"]));
    let per_candidate = 2 * 3;
    for r in 0..per_candidate {
        assert_eq!(rows[r], rows[r + per_candidate], "candidate 1, row {r}");
        assert_eq!(rows[r], rows[r + 2 * per_candidate], "candidate 2, row {r}");
    }
    let [a, b, _] = rows[0];
    assert_ne!(a, b, "a row draws a sequence, not one value");
}

#[test]
fn module_draws_differ_by_entity_scenario_step_and_seed() {
    let iso = open(DRAWS);
    let rows = draws(&iso, keyed(2.0, 1, &[4, 9], &["a", "b", "c"]));
    let firsts: std::collections::BTreeSet<_> = rows.iter().map(|r| r[0]).collect();
    assert_eq!(firsts.len(), 6, "every (entity, scenario) its own stream");

    assert_ne!(
        rows,
        draws(&iso, keyed(3.0, 1, &[4, 9], &["a", "b", "c"])),
        "another step draws afresh"
    );
    let other = open_with(
        DRAWS,
        IsolateOpts {
            seed: 8,
            heap_mb: 256,
            read_ctx: None,
        },
    );
    assert_ne!(
        rows,
        draws(&other, keyed(2.0, 1, &[4, 9], &["a", "b", "c"])),
        "another run seed draws afresh"
    );
}

/// The isolate's half of `module_draws_do_not_depend_on_batch_size` (the whole run is in
/// the radish integration test): a row alone in its batch draws what it drew among others.
#[test]
fn module_draws_do_not_depend_on_batch_split() {
    let iso = open(DRAWS);
    let whole = draws(&iso, keyed(5.0, 2, &[4, 9], &["a", "b", "c"]));
    // (scenario 9, entity b) of candidate 1: row (1 * 2 + 1) * 3 + 1.
    let alone = draws(&iso, keyed(5.0, 1, &[9], &["b"]));
    assert_eq!(alone, vec![whole[10]]);
    let split = draws(&iso, keyed(5.0, 1, &[9], &["c", "b"]));
    assert_eq!(split[1], whole[10], "and whatever entities share its batch");
    assert_eq!(
        draws(&iso, keyed(5.0, 2, &[4, 9], &["a", "b", "c"])),
        whole,
        "restarted per call, not continued"
    );
}

#[test]
fn math_random_in_a_batched_export_is_refused() {
    let iso = open("export function p(b){return {action:{x:[Math.random()]}}}");
    let input = keyed(0.0, 1, &[0], &["a"]);
    match iso.call("p", input.0, input.1) {
        Err(DecisionCallError::Thrown { export, why, .. }) => {
            assert_eq!(export, "p");
            assert!(
                why.contains("Math.random is not available in `p`"),
                "says what: {why}"
            );
            assert!(
                why.contains("batch.random(row)"),
                "says what instead: {why}"
            );
        }
        other => panic!("expected Math.random refused, got {other:?}"),
    }
}

#[test]
fn batch_random_refuses_a_row_outside_the_batch() {
    let iso = open(
        "export function p(b){
           const out = [];
           for (const row of [-1, 1.5, 2, '0']) {
             try { b.random(row); out.push(0); }
             catch (e) { out.push(String(e.message).includes('batch.random(row)') ? 1 : 2); }
           }
           return {action:{x:out}};
         }",
    );
    let input = keyed(0.0, 1, &[0, 1, 2, 3], &["a"]);
    let (header, data) = iso.call("p", input.0, input.1).expect("the call succeeds");
    let cols = decode_columns(&header, &data).expect("decodes");
    assert_eq!(
        cols.get("action", "x").unwrap(),
        &[1.0, 1.0, 0.0, 1.0],
        "-1, 1.5 and '0' refused; row 2 of 4 draws"
    );
}

#[test]
fn batch_random_without_row_keys_is_refused() {
    let iso = open("export function p(b){return {action:{x:[b.random(0)]}}}");
    let (header, data) = BatchBuilder::new(0.0, 1).finish();
    match iso.call("p", header, data) {
        Err(DecisionCallError::Thrown { why, .. }) => {
            assert!(why.contains("no row keys"), "{why}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The loaders keep their seed: restarted per call from (seed, export, arguments).
#[test]
fn math_random_in_a_loader_is_seeded_per_call() {
    const SAMPLER: &str =
        "export const sampler = (_ctx, req) => Array.from({length: req.n}, () => Math.random());";
    let opts = |seed| IsolateOpts {
        seed,
        heap_mb: 256,
        read_ctx: None,
    };
    let one = open_with(SAMPLER, opts(42));
    let two = open_with(SAMPLER, opts(42));
    let other = open_with(SAMPLER, opts(43));
    let call = |iso: &DecisionIsolate, n: u32| {
        iso.call_json("sampler", format!(r#"[{{"n":{n}}}]"#))
            .expect("the sampler answers")
    };
    let first = call(&one, 4);
    assert_eq!(first, call(&two, 4), "same seed, same call: same draws");
    assert_eq!(first, call(&one, 4), "re-seeded per call, not continued");
    assert_ne!(first, call(&other, 4), "another seed draws afresh");
    let values: Vec<f64> = serde_json::from_str(&first).unwrap();
    let distinct: std::collections::BTreeSet<_> = values.iter().map(|v| v.to_bits()).collect();
    assert_eq!(distinct.len(), 4);
}

/// A `batch.random` is bound to its call (review M3 minor 1): one a module keeps past its
/// call refuses in a later one, whether or not it drew in its own, and never takes the later
/// call's seeds from that call's own `batch.random`.
#[test]
fn a_kept_batch_random_cannot_draw_in_a_later_call() {
    for drew in [false, true] {
        let iso = open(&format!(
            "let kept = null;
             export function p(b) {{
               if (kept === null) {{
                 kept = b.random;
                 return {{action:{{x:[{drew} ? kept(0) : 0, 0]}}}};
               }}
               let refused = 0;
               try {{ kept(0); }} catch (e) {{
                 refused = String(e.message).includes('kept past the call') ? 1 : 2;
               }}
               return {{action:{{x:[refused, b.random(0)]}}}};
             }}"
        ));
        // Two rows (two entities): the answer is two values per column.
        let first = keyed(0.0, 1, &[0], &["a", "b"]);
        iso.call("p", first.0, first.1)
            .expect("the first call succeeds");
        let second = keyed(1.0, 1, &[0], &["a", "b"]);
        let (header, data) = match iso.call("p", second.0, second.1) {
            Ok(answer) => answer,
            Err(e) => panic!("drew={drew}: the later call fails: {e:?}"),
        };
        let cols = decode_columns(&header, &data).expect("decodes");
        let x = cols.get("action", "x").unwrap();
        assert_eq!(
            x[0], 1.0,
            "drew={drew}: the kept batch.random is refused, saying why"
        );
        assert!(
            (0.0..1.0).contains(&x[1]),
            "drew={drew}: the call's own draws"
        );
    }
}

/// The refusal names the export it was handed to.
#[test]
fn a_kept_batch_random_names_its_call() {
    let iso = open(
        "let kept = null;
         export function p(b) {
           if (kept === null) { kept = b.random; return {action:{x:[0]}}; }
           return {action:{x:[kept(0)]}};
         }",
    );
    let first = keyed(0.0, 1, &[0], &["a"]);
    iso.call("p", first.0, first.1)
        .expect("the first call succeeds");
    let second = keyed(1.0, 1, &[0], &["a"]);
    match iso.call("p", second.0, second.1) {
        Err(DecisionCallError::Thrown { why, .. }) => {
            assert!(why.contains("kept past the call"), "{why}");
            assert!(why.contains("`p`"), "names the export: {why}");
        }
        other => panic!("expected the kept draw refused, got {other:?}"),
    }
}

/// DE-30: the module's top level draws from the run's seed, as a loader does: it ran at
/// `rngState = 0` whatever the seed, so every run's top-level draws were the same.
#[test]
fn math_random_at_the_top_level_is_seeded_by_the_run() {
    const TOP: &str = "const drawn = [Math.random(), Math.random()];
export const sampler = () => drawn;";
    let opts = |seed| IsolateOpts {
        seed,
        heap_mb: 256,
        read_ctx: None,
    };
    let call = |seed: u64| {
        open_with(TOP, opts(seed))
            .call_json("sampler", "[]".into())
            .expect("the sampler answers")
    };
    assert_eq!(call(42), call(42), "same seed, same top-level draws");
    assert_ne!(
        call(42),
        call(43),
        "another seed draws afresh at the top level"
    );
}
