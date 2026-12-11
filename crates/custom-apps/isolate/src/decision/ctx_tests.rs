//! The loaders' read-only `ctx` against a host written in Rust: reads reach
//! it through the broker, writes are refused before they leave the isolate,
//! and a ctx a loader stashed is inert in a batched call.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::tests::{batch, column, open_with};
use super::{IsolateOpts, ReadCtx};
use oxy_api_custom_apps_functions::custom_apps_functions::host::FunctionCapabilities;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::host_error::HostError;

/// Answers every read with what it was asked; records every call it gets.
#[derive(Default)]
pub(super) struct ReadsHost {
    calls: Mutex<Vec<String>>,
}

impl ReadsHost {
    pub(super) fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn saw(&self, call: String, answer: Value) -> Result<Value, HostError> {
        self.calls.lock().unwrap().push(call);
        Ok(answer)
    }
    fn write(&self, what: &str) -> Result<Value, HostError> {
        self.calls.lock().unwrap().push(format!("WRITE {what}"));
        Err(HostError::backend("a write reached the host"))
    }
}

impl oxy_custom_apps_runtime::function_host::MathHost for ReadsHost {}
impl oxy_custom_apps_runtime::function_host::ReadPlaneHost for ReadsHost {}

#[async_trait::async_trait]
impl FunctionHost for ReadsHost {
    fn capabilities(&self) -> &dyn oxy_custom_apps_runtime::function_host::RunGrants {
        static EVERYTHING: std::sync::LazyLock<FunctionCapabilities> =
            std::sync::LazyLock::new(crate::test_grants::granting_everything);
        &*EVERYTHING
    }
    async fn query(&self, sql: String) -> Result<Value, HostError> {
        self.saw(format!("query {sql}"), json!({ "rows": [{ "n": 1 }] }))
    }
    async fn query_stream(&self, _: String) -> Result<Value, HostError> {
        self.write("queryStream")
    }
    async fn fetch(&self, _: String, _: Value) -> Result<Value, HostError> {
        self.write("fetch")
    }
    async fn semantic_query(&self, spec: Value) -> Result<Value, HostError> {
        self.saw(
            format!("semantic {spec}"),
            json!({ "rows": [{ "sales": 7 }] }),
        )
    }
    async fn airway_run(&self, _: String, _: Value) -> Result<Value, HostError> {
        self.write("airway")
    }
    async fn warehouse_query(&self, _: Value) -> Result<Value, HostError> {
        self.write("warehouse.query")
    }
    async fn warehouse_write(&self, op: String, _: Value) -> Result<Value, HostError> {
        self.write(&op)
    }
    async fn secrets_set(&self, _: String, _: String) -> Result<Value, HostError> {
        self.write("secrets")
    }
    async fn send_email(&self, _: Value) -> Result<Value, HostError> {
        self.write("email")
    }
    async fn notify(&self, _: Value) -> Result<Value, HostError> {
        self.write("notify")
    }
    async fn events(&self, op: String, _: Value) -> Result<Value, HostError> {
        self.write(&op)
    }
    async fn apps(&self, op: String, _: Value) -> Result<Value, HostError> {
        self.write(&op)
    }
    async fn storage(&self, op: String, _: Value) -> Result<Value, HostError> {
        self.write(&op)
    }
    async fn tx(&self, op: String, _: Value) -> Result<Value, HostError> {
        self.write(&op)
    }
    async fn oltp(&self, op: String, payload: Value) -> Result<Value, HostError> {
        if op != "query" {
            return self.write(&op);
        }
        self.saw(
            format!("oltp {payload}"),
            json!({ "rows": [{ "fbm_share": 75 }] }),
        )
    }
    async fn airhouse(&self, op: String, payload: Value) -> Result<Value, HostError> {
        if op != "query" {
            return self.write(&op);
        }
        self.saw(format!("airhouse {payload}"), json!({ "rows": [] }))
    }
}

fn opts(host: &Arc<ReadsHost>) -> IsolateOpts {
    IsolateOpts {
        seed: 3,
        heap_mb: 256,
        read_ctx: Some(ReadCtx::serving(host.clone())),
    }
}

fn json_of(answer: String) -> Value {
    serde_json::from_str(&answer).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_loader_ctx_reads_through_the_host() {
    let host = Arc::new(ReadsHost::default());
    let iso = open_with(
        "export async function currentParameters(ctx) {
           ctx.log('reading');
           const q = await ctx.query('select 1');
           const s = await ctx.semantic.query({ topic: 'sales', measures: ['sales'] });
           const o = await ctx.oltp.query('select * from settings where id = $1', [4]);
           const a = await ctx.airhouse.query('select 2');
           return { values: { q: q.rows[0].n, s: s.rows[0].sales, o: o[0].fbm_share, a: a.rows.length } };
         }",
        opts(&host),
    );
    let answer = json_of(
        iso.call_json("currentParameters", "[]".into())
            .expect("it reads"),
    );
    assert_eq!(
        answer,
        json!({ "values": { "q": 1, "s": 7, "o": 75, "a": 0 } })
    );
    assert_eq!(
        host.calls(),
        vec![
            "query select 1".to_string(),
            r#"semantic {"topic":"sales","measures":["sales"]}"#.to_string(),
            r#"oltp {"sql":"select * from settings where id = $1","params":[4]}"#.to_string(),
            r#"airhouse {"sql":"select 2"}"#.to_string(),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_ctx_writes_are_refused() {
    let host = Arc::new(ReadsHost::default());
    let iso = open_with(
        "export async function initialState(ctx) {
           const writes = [
             () => ctx.oltp.exec('delete from t'), () => ctx.oltp.tx(async () => 1),
             () => ctx.airhouse.exec('drop table t'), () => ctx.airhouse.append('t', []),
             () => ctx.warehouse.insert('db', 't', []), () => ctx.warehouse.exec('db', 'x'),
             () => ctx.warehouse.upsert('db', 't', [], []), () => ctx.tx('db', async () => 1),
             () => ctx.fetch('https://example.com'), () => ctx.secrets.set('k', 'v'),
             () => ctx.email.send({}), () => ctx.notify({}), () => ctx.storage.put('k', 'v'),
             () => ctx.storage.getUploadUrl({}), () => ctx.storage.delete('k'), () => ctx.storage.copy('a', 'b'),
           ];
           const said = [];
           for (const w of writes) {
             try { await w(); said.push('wrote'); } catch (e) { said.push(e.message); }
           }
           let frozen;
           try { ctx.oltp.exec = async () => 'mine'; frozen = ctx.oltp.exec !== undefined && Object.isFrozen(ctx.oltp); }
           catch { frozen = true; }
           return { said, frozen, ctxQueryStream: typeof ctx.queryStream };
         }",
        opts(&host),
    );
    let answer = json_of(
        iso.call_json("initialState", "[]".into())
            .expect("it answers"),
    );
    let said = answer["said"].as_array().unwrap();
    assert_eq!(said.len(), 16);
    assert!(
        said.iter().all(|m| m == "decision models read only"),
        "{said:?}"
    );
    assert_eq!(answer["frozen"], true);
    assert_eq!(answer["ctxQueryStream"], "undefined");
    assert!(
        host.calls().is_empty(),
        "no write left the isolate: {:?}",
        host.calls()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_ctx_stashed_by_a_loader_is_inert_in_a_batch() {
    let host = Arc::new(ReadsHost::default());
    let iso = open_with(
        "let stash;
         export async function initialState(ctx) { stash = ctx; await ctx.query('in loader'); return {}; }
         export async function policy(b) {
           let said = 'ran';
           try { await stash.query('in policy'); } catch (e) { said = e.message; }
           let logged = 'ran';
           try { stash.log('in policy'); } catch (e) { logged = e.message; }
           const closed = 'ctx is only available while initialState, currentParameters or sampler runs';
           return { action: { refused: [said === closed ? 1 : 0], logRefused: [logged === closed ? 1 : 0] } };
         }",
        opts(&host),
    );
    iso.call_json("initialState", "[]".into())
        .expect("the loader runs");
    let input = batch(0.0, 1, &[("state", "s", &[1.0])]);
    assert_eq!(
        column(&iso, "policy", input.clone(), ("action", "refused")),
        vec![1.0]
    );
    assert_eq!(
        column(&iso, "policy", input, ("action", "logRefused")),
        vec![1.0]
    );
    assert_eq!(host.calls(), vec!["query in loader".to_string()]);
}
