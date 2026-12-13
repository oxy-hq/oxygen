//! The call gate around a provider request: [`LlmClient::with_call_gate`]
//! gives a client its gate and who it calls for, and [`LlmClient::gated`] is
//! the one way a request of this crate reaches a provider, so each is asked
//! about first ([`LlmCallGate::admit`]) and told of after
//! ([`LlmCallGate::record`]), once.
//!
//! A client with no gate sends its requests as before. Which callers have one
//! is in `internal-docs/2026-12-11-document-intake-design.md` §5.7.

use std::future::Future;
use std::sync::Arc;

use agentic_core::llm::{LlmCallGate, LlmCallUsage, LlmCaller};

use super::LlmClient;
use crate::genai::ChunkStream;
use crate::{Chunk, LlmError};

/// A client's gate and the caller it answers for.
#[derive(Clone)]
pub(crate) struct Metering {
    gate: Arc<dyn LlmCallGate>,
    caller: Arc<LlmCaller>,
}

impl Metering {
    /// Tell the gate. A record that is not written never fails the call: the
    /// provider already answered it.
    async fn record(&self, usage: &LlmCallUsage) {
        if let Err(e) = self.gate.record(&self.caller, usage).await {
            tracing::warn!(model = %usage.model, "llm usage not recorded: {e}");
        }
    }
}

impl LlmClient {
    /// Put every provider request of this client behind `gate`, as `caller`:
    /// a request the gate refuses is not sent ([`LlmError::Refused`]), and one
    /// that is sent is recorded once, with the tokens the provider reported or
    /// as failed.
    pub fn with_call_gate(mut self, gate: Arc<dyn LlmCallGate>, caller: LlmCaller) -> Self {
        self.metering = Some(Metering {
            gate,
            caller: Arc::new(caller),
        });
        self
    }

    /// One provider request. `open` is the provider's `stream` call, not yet
    /// awaited: the gate is asked before it is polled, so a refused request
    /// never leaves.
    pub(crate) async fn gated(
        &self,
        open: impl Future<Output = Result<ChunkStream, LlmError>> + Send,
    ) -> Result<ChunkStream, LlmError> {
        let Some(metering) = self.metering.clone() else {
            return open.await;
        };
        metering
            .gate
            .admit(&metering.caller)
            .await
            .map_err(LlmError::Refused)?;
        let model = self.provider.model_name().to_string();
        match open.await {
            Ok(stream) => Ok(metered(stream, metering, model)),
            Err(e) => {
                metering.record(&LlmCallUsage::failed(&model)).await;
                Err(e)
            }
        }
    }
}

/// `inner`, with its outcome told to the gate once: the usage of its `Done`,
/// or a failure at its first error. A stream that ends with neither is a call
/// with no tokens reported. One dropped before any of these is not recorded.
fn metered(inner: ChunkStream, metering: Metering, model: String) -> ChunkStream {
    Box::pin(async_stream::stream! {
        use tokio_stream::StreamExt as _;
        let mut inner = inner;
        let mut recorded = false;
        while let Some(item) = inner.next().await {
            let usage = match &item {
                Ok(Chunk::Done(usage)) => Some(LlmCallUsage::answered(&model, usage)),
                Err(_) => Some(LlmCallUsage::failed(&model)),
                _ => None,
            };
            if let (Some(usage), false) = (usage, recorded) {
                recorded = true;
                metering.record(&usage).await;
            }
            yield item;
        }
        if !recorded {
            metering
                .record(&LlmCallUsage::answered(&model, &crate::Usage::default()))
                .await;
        }
    })
}

/// A gate for this crate's tests that answers from a script and writes down
/// what it was asked.
#[cfg(test)]
pub(crate) mod fakes {
    use std::sync::{Arc, Mutex};

    use agentic_core::llm::{
        LlmCallGate, LlmCallSource, LlmCallUsage, LlmCaller, LlmRecordError, LlmRefusal,
    };

    /// What the gate was asked, in order.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Asked {
        Admit(LlmCaller),
        Record(LlmCaller, LlmCallUsage),
    }

    #[derive(Default)]
    pub(crate) struct FakeGate {
        pub refuse: Option<LlmRefusal>,
        pub record_fails: bool,
        pub asked: Mutex<Vec<Asked>>,
    }

    impl FakeGate {
        pub(crate) fn refusing(refusal: LlmRefusal) -> Arc<Self> {
            Arc::new(Self {
                refuse: Some(refusal),
                ..Self::default()
            })
        }

        pub(crate) fn asked(&self) -> Vec<Asked> {
            self.asked.lock().unwrap().clone()
        }

        pub(crate) fn recorded(&self) -> Vec<LlmCallUsage> {
            (self.asked().into_iter())
                .filter_map(|asked| match asked {
                    Asked::Record(_, usage) => Some(usage),
                    Asked::Admit(_) => None,
                })
                .collect()
        }
    }

    pub(crate) fn caller() -> LlmCaller {
        LlmCaller {
            workspace_id: uuid::Uuid::from_u128(7),
            source: LlmCallSource::Surface("test_surface"),
        }
    }

    #[async_trait::async_trait]
    impl LlmCallGate for FakeGate {
        async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal> {
            self.asked
                .lock()
                .unwrap()
                .push(Asked::Admit(caller.clone()));
            match &self.refuse {
                Some(refusal) => Err(refusal.clone()),
                None => Ok(()),
            }
        }

        async fn record(
            &self,
            caller: &LlmCaller,
            usage: &LlmCallUsage,
        ) -> Result<(), LlmRecordError> {
            self.asked
                .lock()
                .unwrap()
                .push(Asked::Record(caller.clone(), usage.clone()));
            if self.record_fails {
                return Err(LlmRecordError("down".into()));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "metering_tests.rs"]
mod tests;
