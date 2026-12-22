//! The mail source: the reader's one port onto the queue and the bucket that
//! hold real mail. The production adapter is `oxy-server`'s (`AwsMailSource`,
//! SQS and S3); the tests' is [`fake::FakeSource`](super::fake). The reader
//! names only this trait, so its logic runs with no AWS.
//!
//! The adapter is bound to one queue and one bucket. A caller names an object by
//! key alone, so nothing the reader reads from a queue message can point it at
//! another bucket.

use async_trait::async_trait;

/// One message off the queue: the handle that deletes it and its body, which is
/// the SNS envelope as SNS wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueMessage {
    pub receipt: String,
    pub body: String,
}

/// What reading one object found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectRead {
    Bytes(Vec<u8>),
    /// No such object: the notice was handled already.
    Missing,
    /// Larger than the limit asked for; nothing was read.
    TooLarge,
}

/// The source could not answer. Holds a kind of failure, never message content.
#[derive(Debug, thiserror::Error)]
#[error("the mail source failed: {0}")]
pub struct SourceError(pub String);

#[async_trait]
pub trait MailSource: Send + Sync {
    /// One long poll of the queue: up to 10 messages, waiting up to 20 seconds
    /// for the first. An empty batch is not an error.
    async fn receive(&self) -> Result<Vec<QueueMessage>, SourceError>;

    /// The object `key` of the bucket this source is bound to, unless it is
    /// larger than `max_bytes`.
    async fn get_object(&self, key: &str, max_bytes: usize) -> Result<ObjectRead, SourceError>;

    /// Delete the object `key`. Deleting a missing object is not an error.
    async fn delete_object(&self, key: &str) -> Result<(), SourceError>;

    /// Delete a queue message, so it is not delivered again.
    async fn delete_message(&self, receipt: &str) -> Result<(), SourceError>;
}
