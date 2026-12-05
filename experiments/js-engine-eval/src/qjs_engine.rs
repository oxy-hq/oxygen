//! The `rquickjs` (QuickJS) column — the engine LLRT is built on, taken
//! straight from crates.io instead of through LLRT.
//!
//! Two deliberate differences from how LLRT configures it, both of which are
//! findings in their own right:
//!
//! - **No `rust-alloc`.** `Runtime::set_memory_limit` is documented as a no-op
//!   under a custom allocator, and LLRT enables `rust-alloc`. The cap is the
//!   control the Oxy availability design rests on, so this column keeps
//!   QuickJS's own allocator and the cap works.
//! - **An interrupt handler is installed.** LLRT installs none, so nothing can
//!   stop a running function. Here one polls an `AtomicBool` another thread
//!   sets, which is the `parallel`-feature pattern.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Runtime};

use crate::js;
use crate::report::{Case, Outcome, rss_kib};

/// `deno_core::execute_script` runs sloppy-mode script, and `bootstrap.js` is
/// written for it; rquickjs's `eval` defaults to strict. Match deno_core so
/// both columns run the same text under the same semantics.
fn opts() -> EvalOptions {
    let mut o = EvalOptions::default();
    o.global = true;
    o.strict = false;
    o
}

struct Iso {
    // Field order matters: `Context` must drop before `Runtime`.
    ctx: Context,
    runtime: Runtime,
    interrupt: Arc<AtomicBool>,
}

fn create(memory_limit: Option<usize>) -> Result<Iso, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    if let Some(limit) = memory_limit {
        runtime.set_memory_limit(limit);
    }
    let interrupt = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&interrupt);
    runtime.set_interrupt_handler(Some(Box::new(move || flag.load(Ordering::Relaxed))));
    let ctx = Context::full(&runtime).map_err(|e| e.to_string())?;
    ctx.with(|ctx| {
        ctx.eval_with_options::<(), _>(js::DENO_STUB, opts())
            .catch(&ctx)
            .map_err(|e| e.to_string())?;
        ctx.eval_with_options::<(), _>(js::BOOTSTRAP, opts())
            .catch(&ctx)
            .map_err(|e| e.to_string())
    })?;
    Ok(Iso {
        ctx,
        runtime,
        interrupt,
    })
}

fn eval(iso: &Iso, source: &str) -> Result<String, String> {
    iso.ctx.with(|ctx| {
        ctx.eval_with_options::<rquickjs::Value, _>(source, opts())
            .catch(&ctx)
            .map_err(|e| e.to_string())
            .and_then(|v| {
                ctx.json_stringify(v)
                    .catch(&ctx)
                    .map_err(|e| e.to_string())
                    .map(|s| {
                        s.and_then(|s| s.to_string().ok())
                            .unwrap_or_default()
                            .trim_matches('"')
                            .to_string()
                    })
            })
    })
}

fn used_heap(iso: &Iso) -> u64 {
    let usage = iso.runtime.memory_usage();
    usage.memory_used_size.max(0) as u64
}

pub fn run(case: Case) -> Outcome {
    match case {
        Case::Create => {
            let _ = create(Some(crate::HEAP_LIMIT));
            let mut with = Vec::new();
            for _ in 0..crate::CREATE_ITERS {
                let t = Instant::now();
                let iso = create(Some(crate::HEAP_LIMIT)).expect("create");
                with.push(t.elapsed());
                drop(iso);
            }
            // QuickJS has no startup snapshot; the bootstrap is parsed every
            // time. Both columns therefore report the same number here, and
            // that is the finding: there is nothing to subtract.
            Outcome::create(median_us(&with), median_us(&with), None)
        }

        // One context per thread. QuickJS does not require it — a thread can
        // hold many runtimes — but V8 does, so the measurement is taken the
        // same way in both columns: same thread count, same thread stacks
        // counted in RSS. Measuring QuickJS without threads would flatter it
        // by the cost of 16 stacks.
        Case::Memory => {
            use std::sync::Barrier;
            use std::sync::mpsc;

            let base_rss = rss_kib();
            let n = crate::LIVE_CONTEXTS;
            let hold = Arc::new(Barrier::new(n + 1));
            let release = Arc::new(Barrier::new(n + 1));
            let (tx, rx) = mpsc::channel();

            let threads: Vec<_> = (0..n)
                .map(|_| {
                    let (hold, release, tx) = (Arc::clone(&hold), Arc::clone(&release), tx.clone());
                    std::thread::spawn(move || {
                        let iso = create(Some(crate::HEAP_LIMIT)).expect("create");
                        let _ = tx.send(used_heap(&iso));
                        hold.wait();
                        release.wait();
                        drop(iso);
                    })
                })
                .collect();

            hold.wait();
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
            let iso = create(Some(crate::HEAP_LIMIT)).expect("create");
            let src = js::hot_loop(crate::HOT_CALLS, crate::HOT_ROUNDS);
            let t = Instant::now();
            let got = eval(&iso, &src);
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
            let iso = create(Some(crate::HEAP_LIMIT)).expect("create");
            let src = js::json_workload(crate::JSON_ROWS);
            let t = Instant::now();
            let got = eval(&iso, &src);
            let elapsed = t.elapsed();
            let heap_after = used_heap(&iso);
            Outcome::json(elapsed, got.clone().ok(), heap_after, got.err())
        }

        Case::MemCap => {
            let iso = create(Some(crate::CAP_BYTES)).expect("create");
            let src = js::allocate_until_stopped(crate::ALLOC_CHUNKS);
            let t = Instant::now();
            let got = eval(&iso, &src);
            let elapsed = t.elapsed();
            Outcome::mem_cap(
                elapsed,
                // QuickJS reports the cap as an ordinary exception, so there
                // is no out-of-band flag to read: the message is the signal.
                got.as_ref().err().is_some_and(|e| {
                    let e = e.to_lowercase();
                    e.contains("out of memory") || e.contains("oom")
                }),
                match &got {
                    Ok(v) => format!("returned normally: {v}"),
                    Err(e) => e.clone(),
                },
                got.is_err(),
            )
        }

        Case::Interrupt => {
            let iso = create(Some(crate::HEAP_LIMIT)).expect("create");
            let flag = Arc::clone(&iso.interrupt);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(crate::INTERRUPT_AFTER_MS));
                flag.store(true, Ordering::Relaxed);
            });
            let t = Instant::now();
            let got = eval(&iso, js::SPIN_FOREVER);
            let elapsed = t.elapsed();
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
