//! The mail-in queue reader's AWS side: the SQS queue and the S3 bucket SES
//! writes to, as the [`MailSource`] port the reader names, and the fleet job
//! that starts it (`custom_apps_fleet_jobs`).
//!
//! The reader's logic is `oxy-api-custom-apps-functions`' (`mail_in::reader`);
//! this is the one production adapter and the place its clients are built. The
//! S3 client is the custom-app storage plane's (`oxy_custom_apps::storage::s3::client`:
//! one credential chain, `AWS_ENDPOINT_URL` honoured), and the SQS client is
//! built from the same `aws_config` defaults.
//!
//! On only when `OXY_MAIL_IN_QUEUE_URL`, `OXY_MAIL_IN_BUCKET` and
//! `OXY_MAIL_IN_DOMAIN` are all set (`HostsConfig`). SQS hides a message from
//! other readers while one holds it and the pipeline queues once per mail id,
//! so a reader on every process that runs singleton work is safe and needs no
//! lease.

use std::sync::Arc;

use async_trait::async_trait;
use aws_config::BehaviorVersion;
use oxy_api_custom_apps_functions::mail_in::QueuedMailIntake;
use oxy_api_custom_apps_functions::mail_in::reader::source::{
    MailSource, ObjectRead, QueueMessage, SourceError,
};
use oxy_api_custom_apps_functions::mail_in::reader::{MailReader, ReaderConfig, run};
use oxy_shared::hosts::HostsConfig;
use oxy_surface_core::seams::FleetJobDeps;

/// The name the job is registered and required under.
pub(crate) const JOB: &str = "custom_app_mail_in_reader";

/// How long SQS holds a long poll open waiting for a message.
const WAIT_SECONDS: i32 = 20;

/// The queue and bucket, as the reader reads them.
pub(crate) struct AwsMailSource {
    sqs: aws_sdk_sqs::Client,
    s3: aws_sdk_s3::Client,
    queue_url: String,
    bucket: String,
}

impl AwsMailSource {
    async fn connect(queue_url: String, bucket: String) -> Self {
        let shared = aws_config::load_defaults(BehaviorVersion::latest()).await;
        Self {
            sqs: aws_sdk_sqs::Client::new(&shared),
            s3: oxy_custom_apps::storage::s3::client().await,
            queue_url,
            bucket,
        }
    }
}

fn failed(what: &str, e: impl std::fmt::Display) -> SourceError {
    SourceError(format!("{what}: {e}"))
}

#[async_trait]
impl MailSource for AwsMailSource {
    async fn receive(&self) -> Result<Vec<QueueMessage>, SourceError> {
        let out = self
            .sqs
            .receive_message()
            .queue_url(&self.queue_url)
            .max_number_of_messages(10)
            .wait_time_seconds(WAIT_SECONDS)
            .send()
            .await
            .map_err(|e| {
                failed(
                    "receive_message",
                    aws_sdk_sqs::error::DisplayErrorContext(e),
                )
            })?;
        // A message with no handle cannot be deleted, and one with no body
        // holds no notice: both are skipped, and the queue ages them out.
        Ok(out
            .messages()
            .iter()
            .filter_map(|m| {
                Some(QueueMessage {
                    receipt: m.receipt_handle()?.to_string(),
                    body: m.body()?.to_string(),
                })
            })
            .collect())
    }

    async fn get_object(&self, key: &str, max_bytes: usize) -> Result<ObjectRead, SourceError> {
        let got = self
            .s3
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await;
        let out = match got {
            Ok(out) => out,
            Err(e) if e.as_service_error().is_some_and(|s| s.is_no_such_key()) => {
                return Ok(ObjectRead::Missing);
            }
            Err(e) => {
                return Err(failed(
                    "get_object",
                    aws_sdk_s3::error::DisplayErrorContext(e),
                ));
            }
        };
        if out
            .content_length()
            .is_some_and(|n| usize::try_from(n).map_or(true, |n| n > max_bytes))
        {
            return Ok(ObjectRead::TooLarge);
        }
        let bytes = out
            .body
            .collect()
            .await
            .map_err(|e| failed("reading the object", e))?;
        Ok(ObjectRead::Bytes(bytes.into_bytes().to_vec()))
    }

    async fn delete_object(&self, key: &str) -> Result<(), SourceError> {
        self.s3
            .delete_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map(|_| ())
            .map_err(|e| failed("delete_object", aws_sdk_s3::error::DisplayErrorContext(e)))
    }

    async fn delete_message(&self, receipt: &str) -> Result<(), SourceError> {
        self.sqs
            .delete_message()
            .queue_url(&self.queue_url)
            .receipt_handle(receipt)
            .send()
            .await
            .map(|_| ())
            .map_err(|e| failed("delete_message", aws_sdk_sqs::error::DisplayErrorContext(e)))
    }
}

/// What starts the reader: the queue, the bucket and the mail domain.
fn config_of(hosts: &HostsConfig) -> Option<(String, ReaderConfig, String)> {
    let queue = hosts.mail_in_queue_url.clone()?;
    let bucket = hosts.mail_in_bucket.clone()?;
    let domain = hosts.mail_in_domain.clone()?;
    Some((
        queue,
        ReaderConfig {
            bucket: bucket.clone(),
            domain,
        },
        bucket,
    ))
}

/// The fleet job's start: spawn the reader, or say once that it is off.
pub(crate) fn start(deps: &FleetJobDeps<'_>) {
    let Some((queue_url, config, bucket)) = config_of(&oxy_host_dispatch::hosts::current()) else {
        tracing::info!(
            "mail in: the queue reader is off (OXY_MAIL_IN_QUEUE_URL, OXY_MAIL_IN_BUCKET and \
             OXY_MAIL_IN_DOMAIN must all be set)"
        );
        return;
    };
    let (db, shutdown) = (deps.db.clone(), deps.shutdown.clone());
    tokio::spawn(async move {
        let source = AwsMailSource::connect(queue_url, bucket).await;
        let intake = QueuedMailIntake {
            queue: crate::runtime_host::task_queue(),
        };
        let reader = MailReader::new(Arc::new(source), Arc::new(intake), config);
        tracing::info!("mail in: the queue reader started");
        run(db, reader, shutdown).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(queue: Option<&str>, bucket: Option<&str>, domain: Option<&str>) -> HostsConfig {
        HostsConfig {
            mail_in_queue_url: queue.map(str::to_string),
            mail_in_bucket: bucket.map(str::to_string),
            mail_in_domain: domain.map(str::to_string),
            ..HostsConfig::default()
        }
    }

    #[test]
    fn the_reader_is_on_only_when_all_three_variables_are_set() {
        let all = hosts(Some("https://sqs/q"), Some("b"), Some("in.example.com"));
        let (queue, config, _) = config_of(&all).expect("all three set");
        assert_eq!(queue, "https://sqs/q");
        assert_eq!(
            (config.bucket.as_str(), config.domain.as_str()),
            ("b", "in.example.com")
        );
        for off in [
            hosts(None, Some("b"), Some("d")),
            hosts(Some("q"), None, Some("d")),
            hosts(Some("q"), Some("b"), None),
            hosts(None, None, None),
        ] {
            assert!(config_of(&off).is_none(), "{off:?}");
        }
    }
}
