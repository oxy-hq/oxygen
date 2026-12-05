//! The JS both engines are measured on. One source text per workload, shared
//! by both columns, so a difference in a number is a difference in the engine.

/// The **real** bootstrap script the Oxy Functions runtime runs
/// (`crates/api-custom-apps/src/functions/custom_apps_functions/runtime/bootstrap.js`,
/// ~29 KB), included from the tree rather than restated, so the create cost is
/// the cost of the script that actually ships.
///
/// Every `Deno.core.ops.*` reference in it sits inside a function body, so the
/// script parses and evaluates on a bare context with only [`DENO_STUB`] in
/// scope — which is what lets QuickJS run the identical text.
pub const BOOTSTRAP: &str = include_str!(
    "../../../crates/api-custom-apps/src/functions/custom_apps_functions/runtime/bootstrap.js"
);

/// What stands in for `deno_core`'s own `Deno.core.ops` table.
///
/// Given to **both** engines, so neither is measured against a different
/// global shape. The real ops are never called by these workloads; the
/// bootstrap only closes over the table.
pub const DENO_STUB: &str = "globalThis.Deno = { core: { ops: {} } };";

/// The `decide()` loop from the shipped throughput test
/// (`runtime/tests/decide_throughput.rs`), reduced to a plain script so it can
/// run on both engines without a module loader or a host call in the loop.
///
/// Returns the accumulator, which depends on every iteration — so a result
/// that matches [`expected_accumulator`] is proof the engine did not elide the
/// calls, the same check the shipped test makes.
pub fn hot_loop(calls: u64, rounds: u64) -> String {
    format!(
        r#"
        (() => {{
            const decide = (state, params) => ({{
                order: state.stock < params.reorderPoint ? params.orderQty : 0,
                price: state.stock > params.high ? params.base - params.step : params.base,
            }});
            const params = {{ reorderPoint: 20, orderQty: 40, high: 80, base: 100, step: 5 }};
            let last = 0;
            for (let r = 0; r < {rounds}; r++) {{
                let stock = 50;
                let acc = 0;
                for (let i = 0; i < {calls}; i++) {{
                    const d = decide({{ stock }}, params);
                    stock = stock - (i % 7) + d.order;
                    acc += d.order + d.price + stock;
                }}
                last = acc;
            }}
            return String(last);
        }})()
        "#
    )
}

/// The accumulator [`hot_loop`] must produce, restated in Rust. Copied from
/// `decide_throughput.rs` so the two agree on what a correct run is.
pub fn expected_accumulator(calls: u64) -> i64 {
    let (reorder_point, order_qty, high, base, step) = (20i64, 40i64, 80i64, 100i64, 5i64);
    let mut stock = 50i64;
    let mut acc = 0i64;
    for i in 0..calls as i64 {
        let order = if stock < reorder_point { order_qty } else { 0 };
        let price = if stock > high { base - step } else { base };
        stock = stock - (i % 7) + order;
        acc += order + price + stock;
    }
    acc
}

/// The shape the heap terminations of 2026-10-05 came from: a large base64
/// body, decoded and parsed, then reduced. `atob` comes from the bootstrap, so
/// this exercises the platform's own polyfill on both engines.
///
/// `rows` rows of a small record; returns a checksum that depends on all of
/// them.
pub fn json_workload(rows: usize) -> String {
    format!(
        r#"
        (() => {{
            const rows = [];
            for (let i = 0; i < {rows}; i++) {{
                rows.push({{ id: i, name: "store-" + (i % 37), cents: (i * 97) % 10000, tags: ["a", "b"] }});
            }}
            const text = JSON.stringify(rows);
            const encoded = btoa(text);
            const decoded = atob(encoded);
            const back = JSON.parse(decoded);
            let total = 0;
            for (const r of back) total += r.cents + r.name.length + r.tags.length;
            return String(total) + ":" + String(text.length);
        }})()
        "#
    )
}

/// Allocates in small pieces until something stops it. Holding memory in many
/// small allocations is what reached V8's near-heap-limit callback every time
/// (`custom-app-isolate-limits.md`), so it is what a cap has to be tested
/// with.
///
/// Never returns normally under a cap: either the engine stops it, or it runs
/// to `chunks` and the cap did not work.
pub fn allocate_until_stopped(chunks: usize) -> String {
    format!(
        r#"
        (() => {{
            const keep = [];
            for (let i = 0; i < {chunks}; i++) {{
                const a = new Array(8192);
                for (let j = 0; j < 8192; j++) a[j] = i * j;
                keep.push(a);
            }}
            return "allocated all " + keep.length;
        }})()
        "#
    )
}

/// A loop with no allocation and no host call: the case a wall-clock timeout
/// has to be able to interrupt. The `unrolled` variant is the shape that
/// closed V8's interrupt-check gap behind `--no-turboshaft-loop-unrolling`
/// (`engine/deno/v8_platform.rs`).
pub const SPIN_FOREVER: &str = "(() => { let x = 0; for (;;) { x = (x + 1) % 1000003; } })()";
