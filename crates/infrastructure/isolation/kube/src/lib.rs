//! The isolation port's Kubernetes backend: one Agent Sandbox `SandboxClaim`
//! per environment, drawn from a warm pool, and exec over the API server.
//!
//! The claim's template decides what the pod is. This backend **trusts its
//! config** for that: [`KubeConfig`] must name only warm pools whose
//! SandboxTemplate runs under a microVM runtime class (AWS Nitro Sandboxes),
//! drops the network device when the profile says `network: none`, and sets the
//! limits the profile states. Given that, the grant is `Level::MicroVm` with
//! the network and resources enforced. The TTL is the claim's own
//! `shutdownTime`, which the controller enforces, so a dead worker leaks
//! nothing past it.
//!
//! Nothing here creates a pool, a template or RBAC: that is infrastructure.
//! The worker's ServiceAccount needs create/get/list/watch/delete and, for
//! the idle timeout, patch on `sandboxclaims`, get on `sandboxes` and `pods`, and create+get on
//! `pods/exec`, in the isolation namespace only.

mod claim;
mod cluster;
mod config;
mod env;
mod exec;
mod idle;
mod kill;
mod org_cap;

use async_trait::async_trait;
use chrono::Utc;
use kube::Client;
use oxy_isolation::{
    AcquireRequest, BackendInfo, IsolatedEnv, Isolation, IsolationError, Level, Owner,
};
use tokio::sync::{OnceCell, watch};

use crate::cluster::{Cluster, Waited};
use crate::env::KubeEnv;
use crate::exec::Target;
use crate::idle::Idle;

pub use config::{ConfigError, KubeConfig, KubeProfile, PER_ORG_CAP_VAR, parse_profiles};

pub struct KubeIsolation {
    config: KubeConfig,
    client: OnceCell<Client>,
}

impl KubeIsolation {
    /// With a client already built (tests).
    pub fn new(client: Client, config: KubeConfig) -> Self {
        Self {
            config,
            client: OnceCell::new_with(Some(client)),
        }
    }

    /// With the client built on the first acquire from the in-cluster
    /// ServiceAccount (or the kubeconfig, off cluster). A failure there is a
    /// retryable `Backend` error, and the next acquire tries again.
    pub fn in_cluster(config: KubeConfig) -> Self {
        Self {
            config,
            client: OnceCell::new(),
        }
    }

    async fn client(&self) -> Result<&Client, IsolationError> {
        self.client
            .get_or_try_init(|| async {
                Client::try_default()
                    .await
                    .map_err(|e| IsolationError::Backend(format!("no Kubernetes client: {e}")))
            })
            .await
    }

    /// The claim `id` is made: refuse it, retryably, when it ranks past the
    /// per-org cap among `owner`'s org's live claims (`crate::org_cap`).
    async fn within_org_cap(
        &self,
        cluster: &Cluster,
        id: &str,
        owner: &Owner,
    ) -> Result<(), IsolationError> {
        let (Some(cap), Some(org)) = (self.config.per_org_cap, org_cap::org_of(owner)) else {
            return Ok(());
        };
        // Every claim that can rank ahead of this one is stamped in this
        // claim's second at the latest; list once that second has passed.
        tokio::time::sleep(org_cap::SETTLE).await;
        let claims = cluster.live_claims(&claim::org_selector(org)).await?;
        if org_cap::over_cap(claims, id, cap) {
            tracing::info!(claim = %id, %org, cap, "isolation: the org is at its cap; refusing the claim");
            return Err(org_cap::refusal(cap));
        }
        Ok(())
    }

    /// The claim is made; wait for it and find its pod.
    async fn bind(&self, cluster: &Cluster, claim: &str) -> Result<String, IsolationError> {
        match cluster.wait_ready(claim, self.config.claim_wait).await? {
            Waited::Ready(ready) => cluster.resolve_pod(&ready).await,
            Waited::TimedOut => Err(IsolationError::Capacity(format!(
                "no pod within {:?}",
                self.config.claim_wait
            ))),
        }
    }
}

#[async_trait]
impl Isolation for KubeIsolation {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "kubernetes",
            level: Level::MicroVm,
            capabilities: claim::CAPABILITIES,
        }
    }

    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let profile = claim::check_request(&self.config, &request)?;
        let client = self.client().await?.clone();
        let cluster = Cluster::new(client, &self.config.namespace);
        let now = Utc::now();
        let manifest = claim::claim_manifest(
            request.profile.as_str(),
            profile,
            &request,
            now,
            self.config.claim_wait,
        );
        let id = cluster.create_claim(manifest).await?;
        // From here the claim exists: any failure gives it back.
        // The cap's check waits out the claim's creation second, so it runs
        // beside the bind rather than before it. Either failing ends both:
        // neither has a side effect to finish.
        let bound = {
            let capped = self.within_org_cap(&cluster, &id, &request.owner);
            let binding = self.bind(&cluster, &id);
            tokio::pin!(capped, binding);
            tokio::select! {
                c = &mut capped => match c {
                    Ok(()) => binding.await,
                    Err(error) => Err(error),
                },
                b = &mut binding => match b {
                    Ok(pod) => capped.await.map(|()| pod),
                    Err(error) => Err(error),
                },
            }
        };
        let pod = match bound {
            Ok(pod) => pod,
            Err(error) => {
                if let Err(e) = cluster.delete_claim(&id).await {
                    tracing::warn!(claim = %id, error = %e, "could not delete a claim that never became ready");
                }
                return Err(error);
            }
        };
        let idle = request.idle_timeout.map(|idle| {
            Idle::new(
                cluster.clone(),
                id.clone(),
                idle,
                claim::expires_at(now, request.ttl),
            )
        });
        if let Some(idle) = &idle {
            if let Err(error) = idle.restart().await {
                if let Err(e) = cluster.delete_claim(&id).await {
                    tracing::warn!(claim = %id, error = %e, "could not delete a claim whose idle clock would not start");
                }
                return Err(error);
            }
        }
        Ok(Box::new(KubeEnv {
            target: self.target(&cluster, pod),
            id,
            grant: claim::grant_for(profile, &request),
            cluster,
            idle,
            released: watch::channel(false).0,
            deleted: false,
        }))
    }

    async fn attach(
        &self,
        id: &str,
        owner: &Owner,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let gone = || IsolationError::Gone("no such isolated environment".to_string());
        if !claim::is_claim_name(id) {
            return Err(gone());
        }
        let cluster = Cluster::new(self.client().await?.clone(), &self.config.namespace);
        let object = cluster.get_claim(id).await?.ok_or_else(gone)?;
        let attachable = claim::check_attachable(
            object.metadata.labels.as_ref(),
            object.metadata.annotations.as_ref(),
            owner,
            Utc::now(),
        )
        .ok_or_else(gone)?;
        if object.metadata.deletion_timestamp.is_some() || !claim::claim_ready(&object.data) {
            return Err(gone());
        }
        let profile = self
            .config
            .profiles
            .get(&attachable.profile)
            .ok_or_else(gone)?;
        let pod = cluster.resolve_pod(&object.data).await?;
        let idle = attachable
            .idle
            .map(|idle| Idle::new(cluster.clone(), id.to_string(), idle, attachable.expires_at));
        Ok(Box::new(KubeEnv {
            target: self.target(&cluster, pod),
            id: id.to_string(),
            grant: claim::grant_for_attached(profile, &attachable),
            cluster,
            idle,
            released: watch::channel(false).0,
            deleted: false,
        }))
    }
}

impl KubeIsolation {
    fn target(&self, cluster: &Cluster, pod: String) -> Target {
        Target {
            pods: cluster.pods.clone(),
            pod,
            container: self.config.container.clone(),
        }
    }
}
