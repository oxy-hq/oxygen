//! DOMO's REST API, as the sync loader reads a dataset: its name and
//! description (`dataset().info`), its columns (`dataset().details`), and the
//! AI data dictionary's column descriptions and synonyms (`ai()`).
//!
//! Moved here from `oxy::connector::domo` in domain S7 (F8) without its query
//! half, which was `oxy`'s legacy `Engine` and was deleted with it; a DOMO
//! query runs through the workspace SQL port's DOMO connector.

use oxy_config::model::DOMO as DOMOConfig;
use oxy_config::secret_resolver::SecretResolver;
use oxy_shared::errors::OxyError;
use reqwest::Client;

use self::ai::DOMOAI;
use self::dataset::DOMODataset;

mod ai;
mod dataset;
pub mod types;

#[derive(Debug)]
pub struct DOMO {
    client: Client,
    base_url: String,
}

impl DOMO {
    fn new(client: Client, base_url: String) -> Self {
        Self { client, base_url }
    }

    pub async fn from_config(
        secrets_manager: &dyn SecretResolver,
        config: DOMOConfig,
    ) -> Result<Self, OxyError> {
        let mut headers = reqwest::header::HeaderMap::new();
        let domo_auth_token = secrets_manager
            .resolve_secret(&config.developer_token_var)
            .await
            .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))?
            .ok_or(OxyError::ConfigurationError(format!(
                "DOMO token variable '{}' not found or is empty",
                config.developer_token_var
            )))?;
        let mut auth_value =
            reqwest::header::HeaderValue::from_str(&domo_auth_token).map_err(|err| {
                OxyError::ConfigurationError(format!(
                    "Failed to create header value from DOMO token: {}",
                    err
                ))
            })?;
        auth_value.set_sensitive(true);
        headers.insert("X-DOMO-Developer-Token", auth_value);

        let client = oxy_http::builder(oxy_http::Deadline::Total(oxy_http::REQUEST_TIMEOUT))
            .default_headers(headers)
            .build()
            .map_err(|err| {
                OxyError::ConfigurationError(format!("Failed to build HTTP client: {}", err))
            })?;
        let base_url = format!("https://{}.domo.com/api", config.instance);
        Ok(Self::new(client, base_url))
    }

    fn get(&self, endpoint: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.base_url, endpoint);
        self.client.get(&url)
    }

    pub fn dataset(&self) -> DOMODataset<'_> {
        DOMODataset::new(self)
    }

    pub fn ai(&self) -> DOMOAI<'_> {
        DOMOAI::new(self)
    }
}
