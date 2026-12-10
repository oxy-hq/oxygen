//! The object-store client for callers outside the custom-app domain: the
//! client builder, presigned PUT/GET and `HeadObject`. Each caller names its
//! bucket; the document library reads the asset bucket's name from
//! `oxy_surface_core::config::BootConfig::documents_bucket`.
//!
//! Its callers are not custom-app code: the document library
//! (`oxy-api-documents`, which signs into the custom-app asset bucket under its
//! own `org-documents/` prefix) and the audit chain anchor (`oxy-api-admin`'s
//! verifier and `oxy-server`'s anchor loop, over the anchor's own bucket).
//! Before this module they borrowed the custom-apps core's client, a domain
//! they do not belong to.
//!
//! The custom-apps core keeps its own copy (`planes/storage/s3.rs`) until its
//! storage plane leaves the core: a domain core cannot depend on this crate,
//! which sits beside it in the same tier. The error strings here are the
//! core's, byte for byte, so a caller that moved sees the same messages.

use std::time::Duration;

use aws_config::BehaviorVersion;
use aws_sdk_s3::Client as S3Client;
use aws_sdk_s3::presigning::PresigningConfig;

use oxy_shared::custom_apps_planes::storage::StorageError;

/// Build an S3 client, honoring `AWS_ENDPOINT_URL` (LocalStack/MinIO) with
/// path-style addressing. Every caller outside the custom-apps core builds
/// its client here, so the MinIO path-style flag is written once for them.
pub async fn client() -> S3Client {
    let shared = aws_config::load_defaults(BehaviorVersion::latest()).await;
    let mut builder = aws_sdk_s3::config::Builder::from(&shared);
    if std::env::var("AWS_ENDPOINT_URL")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        builder = builder.force_path_style(true);
    }
    S3Client::from_conf(builder.build())
}

fn presigning(ttl: Duration) -> Result<PresigningConfig, StorageError> {
    PresigningConfig::expires_in(ttl)
        .map_err(|e| StorageError::S3(format!("invalid presign config: {e}")))
}

/// Presigned PUT. Content-Type and Content-Length are part of the signature, so
/// a client that sends a different type or a larger body is rejected by S3
/// itself: the size ceiling is enforced by the object store, not by trust in
/// the browser. No retention tag is bound; the custom-app store, which binds
/// one, signs through its own copy.
pub async fn presign_put(
    bucket: &str,
    key: &str,
    content_type: &str,
    content_length: u64,
    ttl: Duration,
) -> Result<String, StorageError> {
    let signed = client()
        .await
        .put_object()
        .bucket(bucket)
        .key(key)
        .content_type(content_type)
        .content_length(content_length as i64)
        .presigned(presigning(ttl)?)
        .await
        .map_err(|e| StorageError::S3(format!("presign put {key}: {e}")))?;
    Ok(signed.uri().to_string())
}

/// Presigned GET. `download_filename` forces a save-as through
/// `Content-Disposition`.
pub async fn presign_get(
    bucket: &str,
    key: &str,
    ttl: Duration,
    download_filename: Option<String>,
) -> Result<String, StorageError> {
    let mut req = client().await.get_object().bucket(bucket).key(key);
    if let Some(name) = download_filename {
        // Quotes escaped so a crafted filename can't break out of the header.
        let safe = name.replace('"', "");
        req = req.response_content_disposition(format!("attachment; filename=\"{safe}\""));
    }
    let signed = req
        .presigned(presigning(ttl)?)
        .await
        .map_err(|e| StorageError::S3(format!("presign get {key}: {e}")))?;
    Ok(signed.uri().to_string())
}

/// What `HeadObject` says about an object that exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectHead {
    /// Bytes; 0 when the store did not say.
    pub size: i64,
    pub content_type: Option<String>,
}

/// `HeadObject`: `Ok(None)` when the object does not exist.
pub async fn head(bucket: &str, key: &str) -> Result<Option<ObjectHead>, StorageError> {
    match client()
        .await
        .head_object()
        .bucket(bucket)
        .key(key)
        .send()
        .await
    {
        Ok(resp) => Ok(Some(ObjectHead {
            size: resp.content_length().unwrap_or(0),
            content_type: resp.content_type().map(str::to_string),
        })),
        Err(err) => {
            // HeadObject returns a bare 404 with no modeled NoSuchKey body.
            let detail = format!("{err}");
            if err
                .as_service_error()
                .map(|e| e.is_not_found())
                .unwrap_or(false)
                || detail.contains("status: 404")
            {
                Ok(None)
            } else {
                Err(StorageError::S3(format!("head_object {key}: {err}")))
            }
        }
    }
}
