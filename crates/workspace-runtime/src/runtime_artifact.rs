//! Multi-instance read-through for runtime-generated FS artifacts: the S3
//! mirror of result parquet files and chart images. `oxy-compile`'s since domain
//! S3 B2 (`oxy_compile::runtime_artifact`, beside the blob store it is made of);
//! re-exported here at its old path.

pub use oxy_compile::runtime_artifact::*;
