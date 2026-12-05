//! The `deno_core` / V8 glue the decision session needs: loading the module,
//! binding the dispatcher, and turning values into handles.

use std::sync::atomic::{AtomicBool, Ordering};

use deno_core::{JsRuntime, PollEventLoopOptions, v8};
use oxy_surface_core::decision_seam::DecisionHostError;

use super::session::Fatal;

const MODULE_SPECIFIER: &str = "oxy:decision";

/// Compile and evaluate the module as `oxy:decision`; answer its namespace.
pub(super) async fn load_module(
    runtime: &mut JsRuntime,
    artifact_js: String,
    oom: &AtomicBool,
) -> Result<v8::Global<v8::Object>, DecisionHostError> {
    let loaded = |e: &dyn std::fmt::Display| {
        if oom.load(Ordering::SeqCst) {
            DecisionHostError::ModuleLoad("it reached its heap limit while loading".into())
        } else {
            DecisionHostError::ModuleLoad(e.to_string())
        }
    };
    let specifier = deno_core::resolve_url(MODULE_SPECIFIER)
        .map_err(|e| DecisionHostError::Spawn(format!("bad specifier: {e}")))?;
    let module = runtime
        .load_side_es_module_from_code(&specifier, artifact_js)
        .await
        .map_err(|e| loaded(&e))?;
    let evaluated = runtime.mod_evaluate(module);
    runtime
        .run_event_loop(PollEventLoopOptions::default())
        .await
        .map_err(|e| loaded(&e))?;
    evaluated.await.map_err(|e| loaded(&e))?;
    runtime.get_module_namespace(module).map_err(|e| loaded(&e))
}

/// `bind(namespace, hasReadCtx)`: the dispatcher every call goes through.
pub(super) async fn bind_module(
    runtime: &mut JsRuntime,
    bind: &v8::Global<v8::Function>,
    namespace: &v8::Global<v8::Object>,
    read_ctx: bool,
) -> Result<v8::Global<v8::Function>, DecisionHostError> {
    let args = {
        deno_core::scope!(scope, runtime);
        let ns: v8::Local<v8::Value> = v8::Local::new(scope, namespace).into();
        let has_ctx: v8::Local<v8::Value> = v8::Boolean::new(scope, read_ctx).into();
        [v8::Global::new(scope, ns), v8::Global::new(scope, has_ctx)]
    };
    let bound = Box::pin(runtime.call_with_args(bind, &args));
    let dispatch = runtime
        .with_event_loop_promise(bound, PollEventLoopOptions::default())
        .await
        .map_err(|e| DecisionHostError::Spawn(format!("binding the module failed: {e}")))?;
    as_function(runtime, dispatch)
        .ok_or_else(|| DecisionHostError::Spawn("the dispatcher is not a function".into()))
}

pub(super) fn text(scope: &mut v8::PinScope, s: &str) -> Result<v8::Global<v8::Value>, Fatal> {
    let s = v8::String::new(scope, s)
        .ok_or_else(|| Fatal::Js("an argument is too large for the isolate".into()))?;
    Ok(v8::Global::new(scope, v8::Local::<v8::Value>::from(s)))
}

pub(super) fn as_function(
    runtime: &mut JsRuntime,
    value: v8::Global<v8::Value>,
) -> Option<v8::Global<v8::Function>> {
    deno_core::scope!(scope, runtime);
    let local = v8::Local::new(scope, value);
    let function = v8::Local::<v8::Function>::try_from(local).ok()?;
    Some(v8::Global::new(scope, function))
}
