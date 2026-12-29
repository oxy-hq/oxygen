//! The [`PageLoader`] over Airway's Airhouse destination (pipelines design
//! §5.4, §5.7, §6.1): `load_page`, `read_page_ledger` and
//! `swap_replace_stage`, as the app's pipeline loader.
//!
//! - **The dataset is the app's schema** (`app_<writer>`, or its sibling
//!   outside production). The host mints the credential confined to it and to
//!   its `_raw` sibling, so the loader can write nothing else.
//! - **`with_metadata_in_dataset(true)`**: Airway's `_aw_*` metadata tables
//!   (the manifest, the watermarks, `_aw_fold_superseded`) live in the dataset
//!   schema, not `main`, which a credential confined to the app's schemas
//!   cannot write (§6.1). The ledger and the fences are in the dataset schema
//!   either way.
//! - The DSN is asked of the host on every (re)connect, so a long load never
//!   reconnects on an expired credential.

use std::sync::Arc;

use airway::Schema;
use airway::connector::destinations::airhouse::{
    AirhouseDestination, LedgerEntry, PageLoad, PageOutcome, StageSwap, SwapOutcome,
};
use async_trait::async_trait;

use super::run::PageLoader;
use crate::destination_factory::{AirwayCredentialProvider, CredentialProvider};

/// The page types [`PageLoader`] speaks, re-exported so a host that wraps a
/// loader (a test that records what it loads) names them here, not in the
/// engine: this crate is where other Oxy crates enter Airway.
pub mod types {
    pub use airway::Schema;
    pub use airway::connector::destinations::airhouse::{
        LedgerEntry, PageLoad, PageOutcome, ResourceLoad, StageSwap, SwapOutcome,
    };
}

/// An app pipeline's loader: one per page.
pub struct AirhouseLoader {
    destination: AirhouseDestination,
}

impl AirhouseLoader {
    /// A loader into `dataset`, connecting with `dsn` first and with
    /// `provider`'s DSN on every reconnect.
    pub fn new(dsn: &str, dataset: &str, provider: Arc<dyn CredentialProvider>) -> Self {
        let destination = AirhouseDestination::new(dsn, dataset)
            .with_metadata_in_dataset(true)
            .with_credential_provider(Arc::new(AirwayCredentialProvider(provider)));
        Self { destination }
    }
}

#[async_trait]
impl PageLoader for AirhouseLoader {
    async fn read_ledger(
        &self,
        pipeline: &str,
        resource: &str,
        load_id: &str,
    ) -> Result<Option<LedgerEntry>, String> {
        self.destination
            .read_page_ledger(pipeline, resource, load_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn load(&self, page: &PageLoad, schema: &Schema) -> Result<PageOutcome, String> {
        self.destination
            .load_page(page, schema)
            .await
            .map_err(|e| e.to_string())
    }

    async fn swap(&self, swap: &StageSwap, schema: &Schema) -> Result<SwapOutcome, String> {
        self.destination
            .swap_replace_stage(swap, schema)
            .await
            .map_err(|e| e.to_string())
    }
}
