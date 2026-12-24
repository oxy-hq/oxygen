//! The limits a decision isolate runs under: its heap and array-buffer budget
//! (no WebAssembly, shared or resizable buffers outside it), termination, and the grace after which a call that will not stop is
//! abandoned.

use std::sync::Arc;
use std::time::{Duration, Instant};

use oxy_surface_core::decision_seam::DecisionCallError;

use super::IsolateOpts;
use super::tests::{batch, column, open, open_with};
use crate::runtime::{TIMEOUT_GRACE, abandoned_isolates};

/// A loop V8 compiles with no interrupt check unless the process runs under
/// `--no-turboshaft-loop-unrolling` (`v8_platform`), with bounded memory.
const FILL_LOOP: &str = r#"export function grow(b) {
    const keep = [];
    for (let i = 0;; i++) {
        keep.push(new Array(64).fill(i));
        if (keep.length > 20000) keep.length = 0;
    }
}"#;

/// The same loop keeping everything, so it runs into the heap ceiling.
const UNBOUNDED_FILL_LOOP: &str = r#"export function grow(b) {
    const keep = [];
    for (let i = 0;; i++) keep.push(new Array(64).fill(i));
}"#;

/// One native call that runs for minutes: `lastIndexOf` compares every position
/// against a needle that differs only in its last character, in C++ code that
/// never looks at an interrupt. No flag makes it stoppable.
const UNSTOPPABLE: &str = r#"export function grow(b) {
    return "a".repeat(1 << 21).lastIndexOf("a".repeat(1 << 20) + "b");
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
    assert_eq!(abandoned_isolates(), 1, "the call stopped by itself");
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

/// Fail, rather than hang the run, if a call never comes back.
fn exit_after(limit: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        eprintln!("the isolate was never stopped");
        std::process::exit(3);
    });
}

/// `terminate()` lands in an optimized allocating loop. V8 can drop the
/// interrupt check from one; the flag `v8_platform::init` sets keeps it, and a
/// decision isolate has to set it itself: here, as in a process that has run no
/// function yet, it is the first isolate. An abandoned call answers
/// `Terminated` too, so the count is what tells a stop from a leaked thread.
#[test]
fn decision_turbofan_fill_loop_terminates() {
    exit_after(Duration::from_secs(20));
    let iso = Arc::new(open_with(FILL_LOOP, opts(2048)));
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
    assert_eq!(
        abandoned_isolates(),
        0,
        "the isolate thread was left spinning"
    );
}

/// The heap ceiling lands in the same loop. Without the flag V8 aborts the
/// whole process here (`Fatal JavaScript out of memory`).
#[test]
fn decision_turbofan_fill_loop_hits_the_heap_limit() {
    exit_after(Duration::from_secs(40));
    let iso = open_with(UNBOUNDED_FILL_LOOP, opts(128));
    let input = batch(0.0, 1, &[]);
    assert_eq!(
        iso.call("grow", input.0, input.1),
        Err(DecisionCallError::HeapLimit)
    );
    assert_eq!(abandoned_isolates(), 0);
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
