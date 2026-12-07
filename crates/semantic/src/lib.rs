//! The authoring schema of `.view.yml` / `.topic.yml`: the types `oxyc validate`'s
//! committed JSON Schemas (`json-schemas/view.json`, `topic.json`) are generated
//! from (`schemars::schema_for!`).
//!
//! It is not a parser. A semantic file is parsed into a model in exactly one
//! place, `oxy-airlayer-compat` (the airlayer shim), and airlayer's types carry no
//! `JsonSchema` derive, so this crate keeps the shape the schema advertises. The
//! tests in [`models`] hold it to airlayer's enums, which is what keeps the
//! schema from advertising a spelling the engine refuses.
pub mod models;

pub use models::{
    Dimension, DimensionType, Driver, DriverConfidence, DriverDirection, DriverForm,
    DriverStrength, Entity, EntityType, Measure, MeasureFilter, MeasureType, Topic,
    TopicArrayFilter, TopicDateRangeFilter, TopicFilter, TopicFilterType, TopicScalarFilter, View,
};
