//! One acquired environment: a claim, and the pod behind it.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_isolation::{Command, Grant, IsolatedEnv, IsolatedProcess, IsolationError};
use tokio::sync::watch;
use uuid::Uuid;

use crate::cluster::{Cluster, api_err};
use crate::exec::{Run, Target, start_argv, wrap_argv};
use crate::idle::Idle;

pub struct KubeEnv {
    pub(crate) id: String,
    pub(crate) target: Target,
    pub(crate) grant: Grant,
    pub(crate) cluster: Cluster,
    /// The server-side idle clock, when the environment has an idle timeout.
    pub(crate) idle: Option<Arc<Idle>>,
    /// Turns `true` on release, which ends every live process's `exit`.
    pub(crate) released: watch::Sender<bool>,
    /// The claim is known deleted: nothing for `Drop` to do.
    pub(crate) deleted: bool,
}

#[async_trait]
impl IsolatedEnv for KubeEnv {
    fn id(&self) -> &str {
        &self.id
    }

    fn grant(&self) -> &Grant {
        &self.grant
    }

    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        if *self.released.borrow() {
            return Err(IsolationError::Gone(format!("{} was released", self.id)));
        }
        let exec_id = Uuid::new_v4().to_string();
        let argv = wrap_argv(&command, &exec_id)?;
        let guard = match &self.idle {
            Some(idle) => Some(idle.begin().await?),
            None => None,
        };
        let run = Run {
            argv,
            timeout: command.timeout,
            exec_id,
            released: self.released.subscribe(),
            guard,
        };
        match start_argv(&self.target, run).await {
            Ok(process) => Ok(process),
            Err(error) => Err(self.exec_failed(&error).await),
        }
    }

    async fn release(mut self: Box<Self>) -> Result<(), IsolationError> {
        self.released.send_replace(true);
        if let Some(idle) = &self.idle {
            idle.mark_gone();
        }
        self.cluster.delete_claim(&self.id).await?;
        self.deleted = true;
        Ok(())
    }
}

impl KubeEnv {
    /// An exec that did not start: `Gone` when the claim is, else the API's error.
    async fn exec_failed(&self, error: &kube::Error) -> IsolationError {
        if let Ok(false) = self.cluster.claim_exists(&self.id).await {
            return IsolationError::Gone(format!("{} no longer exists (its ttl ran?)", self.id));
        }
        api_err(error, "exec in the pod")
    }
}

impl Drop for KubeEnv {
    fn drop(&mut self) {
        if self.deleted {
            return;
        }
        if self.grant.capabilities.reattach {
            tracing::debug!(claim = %self.id, "a re-attachable environment's handle was dropped; leaving its claim for release, the idle timeout or the ttl");
            return;
        }
        self.released.send_replace(true);
        tracing::warn!(claim = %self.id, "an isolated environment was dropped unreleased; deleting its claim");
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(claim = %self.id, "no runtime to delete the claim on; its ttl will end it");
            return;
        };
        let (cluster, id) = (self.cluster.clone(), self.id.clone());
        handle.spawn(async move {
            if let Err(e) = cluster.delete_claim(&id).await {
                tracing::warn!(claim = %id, error = %e, "deleting a dropped environment's claim failed; its ttl will end it");
            }
        });
    }
}
