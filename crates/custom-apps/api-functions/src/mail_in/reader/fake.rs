//! An in-memory [`MailSource`] for the tests: a queue, a bucket, and a record of
//! what was deleted.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;

use super::source::{MailSource, ObjectRead, QueueMessage, SourceError};

#[derive(Default)]
pub(super) struct FakeSource {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<QueueMessage>,
    objects: HashMap<String, Vec<u8>>,
    /// Keys read, in order.
    reads: Vec<String>,
    deleted_objects: Vec<String>,
    deleted_messages: Vec<String>,
    /// Reading any object fails (the bucket is down).
    reads_fail: bool,
}

impl FakeSource {
    pub(super) fn push(&self, receipt: &str, body: String) {
        self.state.lock().unwrap().queue.push_back(QueueMessage {
            receipt: receipt.to_string(),
            body,
        });
    }

    pub(super) fn put_object(&self, key: &str, bytes: &[u8]) {
        self.state
            .lock()
            .unwrap()
            .objects
            .insert(key.to_string(), bytes.to_vec());
    }

    pub(super) fn fail_reads(&self) {
        self.state.lock().unwrap().reads_fail = true;
    }

    pub(super) fn reads(&self) -> Vec<String> {
        self.state.lock().unwrap().reads.clone()
    }

    pub(super) fn deleted_objects(&self) -> Vec<String> {
        self.state.lock().unwrap().deleted_objects.clone()
    }

    pub(super) fn deleted_messages(&self) -> Vec<String> {
        self.state.lock().unwrap().deleted_messages.clone()
    }
}

#[async_trait]
impl MailSource for FakeSource {
    async fn receive(&self) -> Result<Vec<QueueMessage>, SourceError> {
        let mut state = self.state.lock().unwrap();
        let n = state.queue.len().min(10);
        Ok(state.queue.drain(..n).collect())
    }

    async fn get_object(&self, key: &str, max_bytes: usize) -> Result<ObjectRead, SourceError> {
        let mut state = self.state.lock().unwrap();
        state.reads.push(key.to_string());
        if state.reads_fail {
            return Err(SourceError("the bucket is down".into()));
        }
        Ok(match state.objects.get(key) {
            None => ObjectRead::Missing,
            Some(bytes) if bytes.len() > max_bytes => ObjectRead::TooLarge,
            Some(bytes) => ObjectRead::Bytes(bytes.clone()),
        })
    }

    async fn delete_object(&self, key: &str) -> Result<(), SourceError> {
        let mut state = self.state.lock().unwrap();
        state.objects.remove(key);
        state.deleted_objects.push(key.to_string());
        Ok(())
    }

    async fn delete_message(&self, receipt: &str) -> Result<(), SourceError> {
        self.state
            .lock()
            .unwrap()
            .deleted_messages
            .push(receipt.to_string());
        Ok(())
    }
}
