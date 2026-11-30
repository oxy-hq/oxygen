use std::{collections::HashMap, sync::Arc};

use itertools::Itertools;
use minijinja::value::Object;
use schemars::schema::SchemaObject;
use serde::Serialize;

use crate::config::model::{SemanticModels, Variables};
use oxy_shared::errors::OxyError;

#[derive(Debug, Clone, Serialize)]
pub struct SemanticVariablesContexts {
    variables: HashMap<String, Variables>,
}

impl SemanticVariablesContexts {
    pub fn new(models: HashMap<String, SemanticModels>) -> Result<Self, OxyError> {
        Ok(SemanticVariablesContexts {
            variables: models
                .into_iter()
                .map(|(table_name, model)| {
                    model
                        .dimensions
                        .into_iter()
                        .map(|dim| {
                            let dim_name = dim.name.clone();
                            dim.try_into().map(|s| (dim_name, s))
                        })
                        .try_collect::<(String, SchemaObject), Vec<_>, OxyError>()
                        .map(|variables| {
                            (
                                table_name,
                                Variables {
                                    variables: variables.into_iter().collect(),
                                },
                            )
                        })
                })
                .try_collect::<(String, Variables), HashMap<String, Variables>, OxyError>()?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SemanticDimensionsContexts {
    pub dimensions: HashMap<String, SchemaObject>,
}

impl Object for SemanticVariablesContexts {
    fn get_value(
        self: &Arc<Self>,
        key: &minijinja::value::Value,
    ) -> Option<minijinja::value::Value> {
        let key = key.as_str()?;
        tracing::info!("Fetching semantic variable for key: {}", key);
        tracing::info!("Available variables: {:?}", self.variables.keys());
        self.variables
            .get(key)
            .map(|variable| minijinja::value::Value::from_object(variable.clone()))
    }
}

impl Object for SemanticDimensionsContexts {
    fn get_value(
        self: &Arc<Self>,
        key: &minijinja::value::Value,
    ) -> Option<minijinja::value::Value> {
        let key = key.as_str()?;
        tracing::info!("Fetching semantic dimension for key: {}", key);
        tracing::info!("Available dimensions: {:?}", self.dimensions.keys());
        self.dimensions
            .get(key)
            .map(|variable| minijinja::value::Value::from_serialize(serde_json::json!(variable)))
    }
}
