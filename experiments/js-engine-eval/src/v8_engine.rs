//! The `deno_core` (V8) column, built the way `engine/deno.rs` builds it: the
//! same V8 flag, the same bootstrap snapshot, the same near-heap-limit
//! callback and the same thread-safe terminate handle.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deno_core::{JsRuntime, JsRuntimeForSnapshot, RuntimeOptions, v8};

use crate::js;
use crate::report::{Case, Outcome, rss_kib};

/// Copied from `engine/deno/v8_platform.rs`. Without it an optimised
/// allocating loop loses its interrupt check and neither terminate nor the
/// heap callback lands — so the interrupt case would measure a V8 built
/// differently from the one that ships.
const V8_FLAGS: &[&str] = &["--no-turboshaft-loop-unrolling"];

/// Copied from `engine/deno.rs`: the near-limit callback must return a limit
/// above the current one or V8 aborts the process immediately.
const HEAP_LIMIT_GRACE_BYTES: usize = 32 * 1024 * 1024;
const HEAP_LIMIT_RATCHET_BYTES: usize = 1024 * 1024;

fn init_platform() {
    use std::sync::OnceLock;
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let mut args = vec!["js-engine-eval".to_string()];
        args.extend(V8_FLAGS.iter().map(|f| (*f).to_string()));
        deno_core::v8_set_flags(args);
        JsRuntime::init_platform(None);
    });
}

/// The bootstrap snapshot, built once, exactly as `engine/deno/snapshot.rs`
/// builds it.
fn snapshot() -> Option<&'static [u8]> {
    use std::sync::OnceLock;
    static SNAPSHOT: OnceLock<Option<&'static [u8]>> = OnceLock::new();
    *SNAPSHOT.get_or_init(|| {
        init_platform();
        let built = std::panic::catch_unwind(|| {
            let mut rt = JsRuntimeForSnapshot::try_new(RuntimeOptions::default())
                .map_err(|e| e.to_string())?;
            // No `js::DENO_STUB` here: deno_core builds the real
            // `globalThis.Deno.core` itself and reads its own members back out
            // of the global when a runtime starts, so assigning over `Deno`
            // makes `JsRuntime::new` panic in
            // `initialize_deno_core_ops_bindings`. Each engine gets its own
            // native op-table shape; the bootstrap only closes over it.
            rt.execute_script("oxy:bootstrap", js::BOOTSTRAP)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(rt.snapshot())
        });
        match built {
            Ok(Ok(bytes)) => Some(&*Box::leak(bytes)),
            _ => None,
        }
    })
}

struct Iso {
    runtime: JsRuntime,
    oom: Arc<AtomicBool>,
}

fn create(heap_limit: Option<usize>, use_snapshot: bool) -> Iso {
    init_platform();
    let snap = if use_snapshot { snapshot() } else { None };
    let mut runtime = JsRuntime::new(RuntimeOptions {
        startup_snapshot: snap,
        create_params: heap_limit.map(|max| v8::CreateParams::default().heap_limits(0, max)),
        ..Default::default()
    });
    let oom = Arc::new(AtomicBool::new(false));
    if heap_limit.is_some() {
        let handle = runtime.v8_isolate().thread_safe_handle();
        let flag = Arc::clone(&oom);
        runtime.add_near_heap_limit_callback(move |current, _initial| {
            let repeat = flag.swap(true, Ordering::Relaxed);
            handle.terminate_execution();
            if repeat {
                current + HEAP_LIMIT_RATCHET_BYTES
            } else {
                current + HEAP_LIMIT_GRACE_BYTES
            }
        });
    }
    if snap.is_none() {
        runtime
            .execute_script("oxy:bootstrap", js::BOOTSTRAP)
            .expect("bootstrap");
    }
    Iso { runtime, oom }
}

/// Runs `source` and returns its completion value as a string.
fn eval(iso: &mut Iso, source: &str) -> Result<String, String> {
    let global = iso
        .runtime
        .execute_script("oxy:eval", source.to_string())
        .map_err(|e| e.to_string())?;
    let runtime = &mut iso.runtime;
    deno_core::scope!(scope, runtime);
    let local = v8::Local::new(scope, global);
    Ok(local.to_rust_string_lossy(scope))
}

fn used_heap(iso: &mut Iso) -> u64 {
    let stats = iso.runtime.v8_isolate().get_heap_statistics();
    stats.used_heap_size() as u64
}

/// Every V8 case runs inside an entered Tokio runtime, because `JsRuntime`
/// requires one: V8 posts delayed tasks and deno_core aborts the process when
/// there is no reactor to honour them ("V8 posted a delayed task, but this
/// isolate was created outside of a tokio runtime context"). The shipped
/// runtime meets this by building a Tokio runtime on each isolate thread
/// (`runtime/isolate_thread.rs`).
///
/// This is a hosting constraint, not a cost: it is listed in the writeup
/// because an engine swap inherits it, and QuickJS does not have it.
fn in_tokio<T>(f: impl FnOnce() -> T) -> T {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("tokio runtime");
    let _guard = rt.enter();
    f()
}

pub fn run(case: Case) -> Outcome {
    in_tokio(|| run_inner(case))
}

fn run_inner(case: Case) -> Outcome {
    match case {
        Case::Create => {
            // Warm: build the snapshot and let V8 initialise before timing.
            let _ = create(Some(crate::HEAP_LIMIT), true);
            let mut with = Vec::new();
            for _ in 0..crate::CREATE_ITERS {
                let t = Instant::now();
                let iso = create(Some(crate::HEAP_LIMIT), true);
                with.push(t.elapsed());
                drop(iso);
            }
            let mut without = Vec::new();
            for _ in 0..crate::CREATE_ITERS {
                let t = Instant::now();
                let iso = create(Some(crate::HEAP_LIMIT), false);
                without.push(t.elapsed());
                drop(iso);
            }
            Outcome::create(
                median_us(&with),
                median_us(&without),
                snapshot().map(|s| s.len() as u64),
            )
        }

        // One isolate per thread, because deno_core requires it: a second
        // `JsRuntime` built on a thread that already holds one trips
        // "Cannot create a handle without a HandleScope" and SIGTRAPs the
        // process. That is why the shipped runtime gives every invocation its
        // own OS thread (`warm_pool.rs`, `isolate_thread.rs`), and it is the
        // arrangement this case has to measure.
        Case::Memory => {
            use std::sync::Barrier;
            use std::sync::mpsc;

            let base_rss = rss_kib();
            let n = crate::LIVE_CONTEXTS;
            // All threads hold their isolate until every one of them has it.
            let hold = Arc::new(Barrier::new(n + 1));
            let release = Arc::new(Barrier::new(n + 1));
            let (tx, rx) = mpsc::channel();

            let threads: Vec<_> = (0..n)
                .map(|_| {
                    let (hold, release, tx) = (Arc::clone(&hold), Arc::clone(&release), tx.clone());
                    std::thread::spawn(move || {
                        in_tokio(|| {
                            let mut iso = create(Some(crate::HEAP_LIMIT), true);
                            let _ = tx.send(used_heap(&mut iso));
                            hold.wait();
                            release.wait();
                            drop(iso);
                        })
                    })
                })
                .collect();

            hold.wait();
            // Every isolate is alive right now.
            let rss = rss_kib();
            let engine_reported: u64 = (0..n).filter_map(|_| rx.recv().ok()).sum();
            release.wait();
            for t in threads {
                let _ = t.join();
            }

            Outcome::memory(
                (rss.saturating_sub(base_rss)) as f64 / n as f64,
                engine_reported as f64 / n as f64,
                base_rss,
            )
        }

        Case::HotLoop => {
            let mut iso = create(Some(crate::HEAP_LIMIT), true);
            let src = js::hot_loop(crate::HOT_CALLS, crate::HOT_ROUNDS);
            let t = Instant::now();
            let got = eval(&mut iso, &src);
            let elapsed = t.elapsed();
            let expected = js::expected_accumulator(crate::HOT_CALLS).to_string();
            Outcome::throughput(
                crate::HOT_CALLS * crate::HOT_ROUNDS,
                elapsed,
                got.as_deref() == Ok(expected.as_str()),
                got.err(),
            )
        }

        Case::Json => {
            let mut iso = create(Some(crate::HEAP_LIMIT), true);
            let src = js::json_workload(crate::JSON_ROWS);
            let t = Instant::now();
            let got = eval(&mut iso, &src);
            let elapsed = t.elapsed();
            let heap_after = used_heap(&mut iso);
            Outcome::json(elapsed, got.clone().ok(), heap_after, got.err())
        }

        Case::MemCap => {
            let mut iso = create(Some(crate::CAP_BYTES), true);
            let src = js::allocate_until_stopped(crate::ALLOC_CHUNKS);
            let t = Instant::now();
            let got = eval(&mut iso, &src);
            let elapsed = t.elapsed();
            Outcome::mem_cap(
                elapsed,
                iso.oom.load(Ordering::Relaxed),
                match &got {
                    Ok(v) => format!("returned normally: {v}"),
                    Err(e) => e.clone(),
                },
                got.is_err(),
            )
        }

        Case::Interrupt => {
            let mut iso = create(Some(crate::HEAP_LIMIT), true);
            let handle = iso.runtime.v8_isolate().thread_safe_handle();
            let fired = Instant::now();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(crate::INTERRUPT_AFTER_MS));
                handle.terminate_execution();
            });
            let t = Instant::now();
            let got = eval(&mut iso, js::SPIN_FOREVER);
            let elapsed = t.elapsed();
            let _ = fired;
            Outcome::interrupt(
                elapsed,
                got.is_err(),
                match &got {
                    Ok(v) => format!("loop returned, never interrupted: {v}"),
                    Err(e) => e.clone(),
                },
            )
        }
    }
}

/// Median, not mean: creating an isolate is a short operation on a shared
/// laptop, so a single scheduling stall moves a mean far more than it moves
/// the number anyone would actually see.
fn median_us(ds: &[Duration]) -> f64 {
    let mut v: Vec<f64> = ds.iter().map(|d| d.as_secs_f64()).collect();
    v.sort_by(|a, b| a.partial_cmp(b).expect("no NaN durations"));
    let mid = v.len() / 2;
    let m = if v.len() % 2 == 0 { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] };
    m * 1e6
}
