//! The limits a decision isolate runs under: its heap and array-buffer budget
//! (no WebAssembly, shared or resizable buffers outside it), termination, and the grace after which a call that will not stop is
//! abandoned.

use std::sync::Arc;
use std::time::{Duration, Instant};

use oxy_surface_core::decision_seam::DecisionCallError;

use super::IsolateOpts;
use super::tests::{batch, column, open, open_with};
use crate::custom_apps_functions::runtime::TIMEOUT_GRACE;

/// A loop TurboFan compiles with no interrupt check on V8 150.4 (see
/// `decision_turbofan_fill_loop_terminates`), with bounded memory.
const UNSTOPPABLE: &str = r#"export function grow(b) {
    const keep = [];
    for (let i = 0;; i++) {
        keep.push(new Array(64).fill(i));
        if (keep.length > 20000) keep.length = 0;
    }
}"#;

fn opts(heap_mb: u32) -> IsolateOpts {
    IsolateOpts {
        seed: 1,
        heap_mb,
        read_ctx: None,
    }
}

#[test]
fn heap_limit_terminates_with_heap_limit() {
    let iso = open_with(
        r#"export function grow(b) {
            const keep = [];
            for (let i = 0;; i++) {
                const row = new Array(64);
                for (let j = 0; j < 64; j++) row[j] = i + j;
                keep.push({ i, row });
            }
        }"#,
        IsolateOpts {
            seed: 1,
            heap_mb: 32,
            read_ctx: None,
        },
    );
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::HeapLimit)
    );
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::Gone)
    );
}

#[test]
fn terminate_stops_infinite_loop() {
    let iso = Arc::new(open("export function spin(b){ while(true){} }"));
    let stopper = Arc::clone(&iso);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        stopper.terminate();
    });
    let started = Instant::now();
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("spin", input.0, input.1),
        Err(DecisionCallError::Terminated)
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("spin", input.0, input.1),
        Err(DecisionCallError::Gone)
    );
}

#[test]
fn typed_array_allocation_beyond_budget_is_refused() {
    // `heap_limits` does not count array-buffer backing stores; the budgeted
    // allocator does. 512 MiB at once, and 8 MiB at a time retained.
    for src in [
        "export function grow(b){ const keep = []; for (;;) keep.push(new Float64Array(64 << 20)); }",
        "export function grow(b){ const keep = []; for (;;) keep.push(new Float64Array(1 << 20)); }",
    ] {
        let iso = open_with(src, opts(32));
        let input = batch(0.0, 1, &[]);
        match iso.call("grow", input.0, input.1) {
            Err(DecisionCallError::HeapLimit) => {}
            Err(DecisionCallError::Thrown { why, .. }) => {
                assert!(why.contains("allocation failed"), "{why}")
            }
            other => panic!("{src}: expected a refusal, got {other:?}"),
        }
    }
}

#[test]
fn terminate_abandons_a_call_that_does_not_stop() {
    // Fail, rather than hang the run, if the call is never abandoned.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(20));
        eprintln!("the call was never abandoned");
        std::process::exit(3);
    });
    let iso = Arc::new(open_with(UNSTOPPABLE, opts(2048)));
    let stopper = Arc::clone(&iso);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1000));
        stopper.terminate();
    });
    let started = Instant::now();
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::Terminated)
    );
    let bound = Duration::from_millis(1000) + TIMEOUT_GRACE + Duration::from_secs(2);
    assert!(started.elapsed() < bound, "{:?}", started.elapsed());
    let again = Instant::now();
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::Gone)
    );
    assert!(
        again.elapsed() < Duration::from_millis(500),
        "an abandoned isolate answers at once"
    );
}

/// KNOWN GAP, not a contract: on V8 150.4 the TurboFan-optimized code of this
/// loop has no interrupt check, so neither the near-heap-limit termination nor
/// `terminate()` from another thread ever lands. With heap pressure V8 then
/// aborts the process (`Fatal JavaScript out of memory`); without it the
/// thread spins forever. `--no-turbofan` makes it terminate. Un-ignore when
/// the platform has a fix (V8 bump or a flag decision).
#[test]
#[ignore = "V8 150.4 TurboFan drops this loop's interrupt check; terminate never lands"]
fn decision_turbofan_fill_loop_terminates() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(8));
        eprintln!("the isolate was never stopped");
        std::process::exit(3);
    });
    let iso = Arc::new(open_with(UNSTOPPABLE, opts(2048)));
    let stopper = Arc::clone(&iso);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1000));
        stopper.terminate();
    });
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::Terminated)
    );
}

/// One probe per check, each `1` when it holds.
fn probes(src: &str, rows: usize) -> Vec<f64> {
    let iso = open(src);
    column(&iso, "probe", batch(0.0, rows, &[]), ("probe", "x"))
}

const ALL_HOLD: f64 = 1.0;

#[test]
fn wasm_is_unavailable() {
    let x = probes(
        r#"export function probe(b) {
            return { probe: { x: [
                typeof WebAssembly === "undefined" ? 1 : 0,
                "WebAssembly" in globalThis ? 0 : 1,
            ] } };
        }"#,
        2,
    );
    assert_eq!(x, vec![ALL_HOLD; 2], "{x:?}");
}

#[test]
fn shared_array_buffer_is_unavailable() {
    let x = probes(
        r#"export function probe(b) {
            return { probe: { x: [
                typeof SharedArrayBuffer === "undefined" ? 1 : 0,
                "SharedArrayBuffer" in globalThis ? 0 : 1,
            ] } };
        }"#,
        2,
    );
    assert_eq!(x, vec![ALL_HOLD; 2], "{x:?}");
}

#[test]
fn resizable_array_buffer_is_refused() {
    let x = probes(
        r#"export function probe(b) {
            const refused = (f) => { try { f(); return 0; } catch { return 1; } };
            const d = Object.getOwnPropertyDescriptor(globalThis, "ArrayBuffer");
            return { probe: { x: [
                refused(() => new ArrayBuffer(8, { maxByteLength: 1 << 30 })),
                // A buffer that would otherwise be resizable never is.
                refused(() => { const ab = new ArrayBuffer(8, { get maxByteLength() { return undefined; } });
                                if (ab.resizable) throw new Error("resizable"); }) ? 0 : 1,
                new ArrayBuffer(16).byteLength === 16 ? 1 : 0,
                new Float64Array(4).length === 4 ? 1 : 0,
                new Float64Array(2).buffer instanceof ArrayBuffer ? 1 : 0,
                new ArrayBuffer(4) instanceof ArrayBuffer ? 1 : 0,
                ArrayBuffer.isView(new Float64Array(1)) ? 1 : 0,
                new Float64Array(2).buffer.constructor === ArrayBuffer ? 1 : 0,
                d && !d.writable && !d.configurable ? 1 : 0,
            ] } };
        }"#,
        9,
    );
    assert_eq!(x, vec![ALL_HOLD; 9], "{x:?}");
}
