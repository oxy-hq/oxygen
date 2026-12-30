//! The `#[op2]` bindings of the decision isolate, in their own extension
//! (`oxy_decision_ext`) so a decision isolate registers none of the `ctx.*`
//! ops a function isolate has.
//!
//! One batched call's columns travel through [`DecisionIo`] in the op state:
//! the session parks the header and buffer, the bootstrap collects each once,
//! and hands the answer back. The session takes the whole `DecisionIo` away
//! after every call, so an op called outside a call finds nothing.
//!
//! The loaders' read-only `ctx` reaches its host through
//! `op_decision_ctx_read`, which builds the four read calls (`ctx.query`,
//! `ctx.semantic.query`, `ctx.oltp.query`, `ctx.airhouse.query`) and no
//! other, onto the function runtime's broker channel ([`DecisionCtx`]). The
//! ctx ops answer only while the session has [`LoaderCallOpen`] in the op
//! state, which it does during a loader call and never during a batched one.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use deno_core::{OpState, op2};
use deno_error::JsErrorBox;

use crate::decision::LoaderCallOpen;
use crate::decision::transport::{DecisionIo, answer_byte_cap};
use crate::decision::world_transport::world_answer_rows;
use crate::runtime::HostCallSender;
use crate::runtime::host_call::HostCall;
use crate::runtime::ops::{self as neutral, FunctionLogs, HostReply, OpContext};

/// What a ctx op says outside a loader call: a ctx a loader stashed is inert
/// in `policy` and `businessLogic`.
const CTX_CLOSED: &str =
    "ctx is only available while initialState, currentParameters or sampler runs";

/// What every write says (the bootstrap refuses them before they get here).
const READ_ONLY: &str = "decision models read only";

fn io(state: &mut OpState) -> Result<&mut DecisionIo, JsErrorBox> {
    state
        .try_borrow_mut::<DecisionIo>()
        .ok_or_else(|| JsErrorBox::generic("no decision call is in progress"))
}

/// The batch header (JSON), once per call.
#[op2]
#[string]
fn op_decision_header(state: &mut OpState) -> Result<String, JsErrorBox> {
    io(state)?
        .header
        .take()
        .ok_or_else(|| JsErrorBox::generic("the batch header was already read"))
}

/// The packed little-endian `f64` columns, once per call. Moved, not copied.
#[op2]
#[buffer]
fn op_decision_columns(state: &mut OpState) -> Result<Vec<u8>, JsErrorBox> {
    io(state)?
        .columns
        .take()
        .ok_or_else(|| JsErrorBox::generic("the batch columns were already read"))
}

/// What a draw says when the batch named no row keys.
const NO_KEYS: &str = "this batch carries no row keys, so batch.random(row) has nothing to seed it";

/// The seeds `batch.random(row)` starts each row from, one per (scenario,
/// entity), scenario-major, as little-endian `u32`s (`seed::RowDraws`). Once
/// per call, on the module's first draw, so a module that never draws pays
/// nothing.
#[op2]
#[buffer]
fn op_decision_row_seeds(state: &mut OpState) -> Result<Vec<u8>, JsErrorBox> {
    let draws = (io(state)?.draws.take()).ok_or_else(|| JsErrorBox::generic(NO_KEYS))?;
    Ok(draws
        .seeds()
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect())
}

/// The module's answer: its header (JSON) and packed columns. Refused, before
/// the buffer is copied, when it is larger than the columns the header
/// declares can hold.
#[op2(fast)]
fn op_decision_return(
    state: &mut OpState,
    #[string] header: String,
    #[buffer] data: &[u8],
) -> Result<(), JsErrorBox> {
    let io = io(state)?;
    let rows = if io.world {
        world_answer_rows(&header).map_err(JsErrorBox::generic)?
    } else {
        io.rows
    };
    let cap = answer_byte_cap(&header, rows).map_err(JsErrorBox::generic)?;
    if data.len() > cap {
        return Err(JsErrorBox::generic(format!(
            "the answer is {} bytes; its declared columns of {rows} rows hold at most {cap} bytes",
            data.len(),
        )));
    }
    io.answer = Some((header, data.to_vec()));
    Ok(())
}

/// The read-only ctx's state, in the op state for the life of a session
/// opened with one: the broker channel, the session's stop flag (an op fails
/// fast once the run is stopped) and its capped log buffer.
pub(crate) struct DecisionCtx(OpContext);

impl DecisionCtx {
    pub(crate) fn new(calls: HostCallSender, stopped: Arc<AtomicBool>) -> Self {
        Self(OpContext {
            call_tx: calls.0,
            cancelled: stopped,
            logs: FunctionLogs(Default::default()),
            // A decision session has no `ctx.sleep`.
            deadline: None,
        })
    }
}

/// The ctx, while a loader call is open.
fn open_ctx(state: &OpState) -> Result<&OpContext, JsErrorBox> {
    if !state.has::<LoaderCallOpen>() {
        return Err(JsErrorBox::generic(CTX_CLOSED));
    }
    (state.try_borrow::<DecisionCtx>())
        .map(|ctx| &ctx.0)
        .ok_or_else(|| JsErrorBox::generic("this decision module was opened without a ctx"))
}

/// The reads a loader may make, each the host call a function's ctx makes.
enum Read {
    Query(String),
    Semantic(serde_json::Value),
    Oltp(serde_json::Value),
    Airhouse(serde_json::Value),
}

impl Read {
    fn parse(what: &str, payload_json: &str) -> Result<Self, JsErrorBox> {
        let payload = || neutral::parse_payload(payload_json);
        Ok(match what {
            "query" => {
                let sql = payload()["sql"].as_str().unwrap_or_default().to_string();
                Self::Query(sql)
            }
            "semantic.query" => Self::Semantic(neutral::parse_semantic_spec(payload_json)?),
            "oltp.query" => Self::Oltp(payload()),
            "airhouse.query" => Self::Airhouse(payload()),
            _ => return Err(JsErrorBox::generic(READ_ONLY)),
        })
    }

    /// The surface name the host's errors are prefixed with.
    fn surface(&self) -> &'static str {
        match self {
            Self::Query(_) => "ctx.query",
            Self::Semantic(_) => "ctx.semantic.query",
            Self::Oltp(_) => "ctx.oltp",
            Self::Airhouse(_) => "ctx.airhouse",
        }
    }

    fn into_call(self, reply: HostReply) -> HostCall {
        let query = || "query".to_string();
        match self {
            Self::Query(sql) => HostCall::Query { sql, reply },
            Self::Semantic(spec) => HostCall::SemanticQuery { spec, reply },
            Self::Oltp(payload) => HostCall::Oltp {
                op: query(),
                payload,
                reply,
            },
            Self::Airhouse(payload) => HostCall::Airhouse {
                op: query(),
                payload,
                reply,
            },
        }
    }
}

/// One read of the loaders' ctx (`what` is `query`, `semantic.query`,
/// `oltp.query` or `airhouse.query`), answered in the function runtime's JSON
/// envelope.
#[op2]
#[string]
async fn op_decision_ctx_read(
    state: Rc<RefCell<OpState>>,
    #[string] what: String,
    #[string] payload_json: String,
) -> Result<String, JsErrorBox> {
    let host = open_ctx(&state.borrow())?.host_sender()?;
    let read = Read::parse(&what, &payload_json)?;
    let surface = read.surface();
    Ok(host
        .call(surface, move |reply| read.into_call(reply))
        .await?)
}

/// `ctx.log`, into the same capped buffer and tracing a function's uses.
#[op2(fast)]
fn op_decision_ctx_log(
    state: &mut OpState,
    #[string] level: &str,
    #[string] message: &str,
) -> Result<(), JsErrorBox> {
    open_ctx(state)?.log(level, message);
    Ok(())
}

deno_core::extension!(
    oxy_decision_ext,
    ops = [
        op_decision_header,
        op_decision_columns,
        op_decision_row_seeds,
        op_decision_return,
        op_decision_ctx_read,
        op_decision_ctx_log,
    ],
);
