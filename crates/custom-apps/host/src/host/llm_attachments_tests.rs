//! `document` and `image` blocks of `ctx.llm.complete`: what the host reads,
//! what it refuses, and what reaches the port. Beside `llm_op_tests.rs`, whose
//! port, gate and runner these use.

use std::collections::HashMap;

use super::*;
use crate::host::LlmAttachment;
use crate::host::llm_attachments::{
    MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS, StoredObjects, lookup_refusal,
};
use oxy_shared::custom_apps_planes::storage::StorageError;

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
const PDF: &[u8] = b"%PDF-1.7 the invoice total is 42";

/// A silo in memory. `reads` says whether the function holds `storage.read`.
pub(super) struct FakeStore {
    objects: HashMap<String, Vec<u8>>,
    reads: bool,
    /// Sizes `head` reports instead of the stored length (an object that grew).
    reported: HashMap<String, u64>,
    loaded: std::sync::atomic::AtomicUsize,
}

impl Default for FakeStore {
    fn default() -> Self {
        Self {
            objects: HashMap::new(),
            reads: true,
            reported: HashMap::new(),
            loaded: Default::default(),
        }
    }
}

impl FakeStore {
    fn holding(objects: &[(&str, &[u8])]) -> Self {
        Self {
            objects: objects
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_vec()))
                .collect(),
            ..Self::default()
        }
    }
}

#[async_trait::async_trait]
impl StoredObjects for FakeStore {
    fn may_read(&self) -> Result<(), HostError> {
        if self.reads {
            return Ok(());
        }
        Err(HostError::capability_missing(
            oxy_custom_apps_runtime::host_error::CapabilityArea::Storage,
            "StorageCapabilityMissing: this function has not declared the `storage.read` \
             capability (add \"storage\": { \"read\": true } to its oxy-app.json entry)",
        ))
    }

    async fn size(&self, key: &str) -> Result<Option<u64>, HostError> {
        Ok(self
            .reported
            .get(key)
            .copied()
            .or_else(|| self.objects.get(key).map(|b| b.len() as u64)))
    }

    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>, HostError> {
        self.loaded
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.objects.get(key).cloned())
    }
}

async fn ask(store: &FakeStore, port: &Fake, request: Value) -> Result<Value, HostError> {
    run_stored(
        port,
        &FakeLedger::default(),
        store,
        &LlmInvocation::default(),
        request,
    )
    .await
}

fn blocks(content: Value) -> Value {
    json!({ "content": content })
}

#[tokio::test]
async fn a_stored_pdf_and_picture_reach_the_port_before_the_text_in_order() {
    let store = FakeStore::holding(&[("in/a.pdf", PDF), ("in/b.png", PNG)]);
    let port = Fake::answering("ok", "end_turn");
    ask(
        &store,
        &port,
        blocks(json!([
            { "type": "text", "text": "read these" },
            { "type": "image", "storageKey": "in/b.png" },
            { "type": "document", "storageKey": "in/a.pdf", "title": "Invoice" },
            { "type": "text", "text": "carefully" },
        ])),
    )
    .await
    .unwrap();
    let seen = port.0.seen.lock().unwrap();
    let call = &seen[0];
    assert_eq!(call.text, "read these\n\ncarefully");
    assert_eq!(call.attachments.len(), 2);
    assert_eq!(call.attachments[0].media_type, "image/png");
    assert_eq!(call.attachments[0].kind, LlmAttachmentKind::Picture);
    assert_eq!(call.attachments[1].media_type, "application/pdf");
    assert_eq!(call.attachments[1].title.as_deref(), Some("Invoice"));
    assert_eq!(call.attachments[1].bytes, PDF);
}

#[tokio::test]
async fn a_text_only_request_carries_no_attachments_and_reads_nothing() {
    // No `storage.read`, and none needed.
    let store = FakeStore {
        reads: false,
        ..FakeStore::default()
    };
    let port = Fake::answering("ok", "end_turn");
    ask(&store, &port, text_request()).await.unwrap();
    assert!(port.0.seen.lock().unwrap()[0].attachments.is_empty());
}

#[tokio::test]
async fn without_storage_read_a_block_is_refused_in_storage_gets_words() {
    let store = FakeStore {
        reads: false,
        ..FakeStore::holding(&[("in/a.pdf", PDF)])
    };
    let port = Fake::answering("ok", "end_turn");
    let err = ask(
        &store,
        &port,
        blocks(json!([{ "type": "document", "storageKey": "in/a.pdf" }])),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.starts_with("StorageCapabilityMissing: "), "{err}");
    assert!(err.contains("`storage.read`"), "{err}");
    assert_eq!(port.calls(), 0);
}

#[tokio::test]
async fn a_missing_object_wrong_bytes_and_a_bad_block_are_each_named() {
    let store = FakeStore::holding(&[("in/a.pdf", PDF), ("in/b.png", PNG)]);
    let cases = [
        (
            json!([{ "type": "document", "storageKey": "in/gone.pdf" }]),
            "LlmBadRequest: no stored object at in/gone.pdf",
        ),
        (
            json!([{ "type": "document", "storageKey": "in/b.png" }]),
            "LlmBadRequest: `in/b.png` is a document block, so it must be a PDF",
        ),
        (
            json!([{ "type": "image", "storageKey": "in/a.pdf" }]),
            "LlmBadRequest: `in/a.pdf` is an image block, so it must be a PNG, JPEG, GIF or WebP",
        ),
        (
            json!([{ "type": "image" }]),
            "LlmBadRequest: each image block needs a `storageKey`",
        ),
        (
            json!([{ "type": "document", "storageKey": "" }]),
            "LlmBadRequest: each document block needs a `storageKey`",
        ),
        (
            json!([{ "type": "document", "storageKey": "in/a.pdf", "title": 5 }]),
            "LlmBadRequest: `title` is a string",
        ),
        (
            json!([{ "type": "image", "storageKey": "in/b.png", "title": "x" }]),
            "LlmBadRequest: `title` is a string",
        ),
        (
            json!([{ "type": "audio", "storageKey": "x" }]),
            "LlmBadRequest: each `content` block must have `type` \"text\", \"document\" or \"image\"",
        ),
    ];
    for (content, said) in cases {
        let port = Fake::answering("ok", "end_turn");
        let err = ask(&store, &port, blocks(content.clone()))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with(said), "{content}: {err}");
        assert_eq!(port.calls(), 0, "{content}");
    }
}

#[tokio::test]
async fn at_most_ten_document_and_image_blocks_in_one_call() {
    let store = FakeStore::holding(&[("k", PNG)]);
    let block = json!({ "type": "image", "storageKey": "k" });
    let port = Fake::answering("ok", "end_turn");
    ask(
        &store,
        &port,
        blocks(json!(vec![block.clone(); MAX_ATTACHMENTS])),
    )
    .await
    .unwrap();
    let err = ask(
        &store,
        &port,
        blocks(json!(vec![block; MAX_ATTACHMENTS + 1])),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("11 document and image blocks"), "{err}");
    assert!(err.contains("past the 10 one call may carry"), "{err}");
    assert_eq!(port.calls(), 1);
}

#[test]
fn every_image_type_is_known_by_its_signature_and_nothing_else_is() {
    let kinds: [(&[u8], &str); 4] = [
        (PNG, "image/png"),
        (&[0xff, 0xd8, 0xff, 0xe0, 0], "image/jpeg"),
        (b"GIF89a....", "image/gif"),
        (b"RIFF\0\0\0\0WEBPVP8 ", "image/webp"),
    ];
    for (bytes, want) in kinds {
        let block = json!({ "storageKey": "k" });
        let reference = AttachmentRef::parse(Claim::Image, block.as_object().unwrap()).unwrap();
        assert_eq!(reference.attach(bytes.to_vec()).unwrap().media_type, want);
    }
    for bytes in [&b"RIFF\0\0\0\0WAVE"[..], b"<svg/>", b"", b"%PDF-1.4"] {
        let block = json!({ "storageKey": "k" });
        let reference = AttachmentRef::parse(Claim::Image, block.as_object().unwrap()).unwrap();
        assert!(reference.attach(bytes.to_vec()).is_err());
    }
}

#[tokio::test]
async fn the_port_failures_for_attachments_are_told_by_label() {
    let store = FakeStore::holding(&[("in/a.pdf", PDF)]);
    let content = json!([{ "type": "document", "storageKey": "in/a.pdf" }]);
    let port = Fake::failing(|| LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Pdf));
    let err = ask(&store, &port, blocks(content.clone()))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmAttachmentNotSupported: the workspace's model does not read PDFs"
    );
    let port = Fake::failing(|| LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Picture));
    let err = ask(&store, &port, blocks(content.clone()))
        .await
        .unwrap_err();
    assert!(err.to_string().ends_with("does not read pictures"), "{err}");
    let port = Fake::failing(|| LlmFailure::BadRequest("a PDF of 9 bytes is past the 5".into()));
    let err = ask(&store, &port, blocks(content)).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmBadRequest: a PDF of 9 bytes is past the 5"
    );
}

#[tokio::test]
async fn the_cap_is_counted_before_any_object_is_read() {
    let store = FakeStore::holding(&[]);
    let port = Fake::answering("ok", "end_turn");
    let calls = LlmInvocation::default();
    let request = || blocks(json!([{ "type": "document", "storageKey": "gone" }]));
    for _ in 0..MAX_LLM_CALLS_PER_INVOCATION {
        let _ = run_stored(&port, &FakeLedger::default(), &store, &calls, request()).await;
    }
    let err = run_stored(&port, &FakeLedger::default(), &store, &calls, request())
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("LlmCallLimit: "), "{err}");
}

#[test]
fn an_attachment_shows_its_size_and_never_its_bytes() {
    let attachment = LlmAttachment {
        kind: LlmAttachmentKind::Pdf,
        media_type: "application/pdf",
        bytes: PDF.to_vec(),
        title: Some("Invoice".into()),
    };
    let shown = format!("{attachment:?}");
    assert!(shown.contains(&format!("bytes: {}", PDF.len())), "{shown}");
    assert!(!shown.contains("invoice total"), "{shown}");
}

/// A PDF of `len` bytes.
fn pdf_of(len: u64) -> Vec<u8> {
    let mut bytes = PDF.to_vec();
    bytes.resize(len as usize, b'x');
    bytes
}

fn two_documents() -> Value {
    blocks(json!([
        { "type": "document", "storageKey": "a" },
        { "type": "document", "storageKey": "b" },
    ]))
}

#[tokio::test]
async fn objects_over_the_byte_bound_together_are_refused_before_any_is_read() {
    let half = MAX_ATTACHMENT_BYTES / 2 + 1;
    let (a, b) = (pdf_of(half), pdf_of(half));
    let store = FakeStore::holding(&[("a", &a), ("b", &b)]);
    let port = Fake::answering("ok", "end_turn");
    let err = ask(&store, &port, two_documents())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("LlmBadRequest: "), "{err}");
    assert!(
        err.contains(&format!("{} bytes together", half * 2)),
        "{err}"
    );
    assert!(
        err.contains(&format!("past the {MAX_ATTACHMENT_BYTES}")),
        "{err}"
    );
    assert_eq!(store.loaded.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(port.calls(), 0);
}

#[tokio::test]
async fn objects_exactly_at_the_byte_bound_pass() {
    let half = MAX_ATTACHMENT_BYTES / 2;
    let (a, b) = (pdf_of(half), pdf_of(half));
    let store = FakeStore::holding(&[("a", &a), ("b", &b)]);
    let port = Fake::answering("ok", "end_turn");
    ask(&store, &port, two_documents()).await.unwrap();
    assert_eq!(store.loaded.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_missing_object_is_still_the_missing_object_error_and_nothing_is_read() {
    let store = FakeStore::holding(&[("a", PDF)]);
    let port = Fake::answering("ok", "end_turn");
    let err = ask(&store, &port, two_documents())
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "LlmBadRequest: no stored object at b");
    assert_eq!(store.loaded.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_object_that_grew_between_head_and_read_is_refused() {
    let mut store = FakeStore::holding(&[("a", PDF), ("b", PDF)]);
    // Head said 9 bytes; the read returns more.
    store.reported.insert("a".into(), 9);
    let port = Fake::answering("ok", "end_turn");
    let err = ask(&store, &port, two_documents())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("LlmBadRequest: the stored objects are "),
        "{err}"
    );
    assert!(err.contains("one call may carry"), "{err}");
    assert_eq!(port.calls(), 0);
}

/// A key the storage plane refuses is the function's own argument error, like
/// every other block failure, so it carries the label an app matches on and
/// the host-call classifier reads as `bad_request`. The storage sentence is
/// kept word for word.
#[test]
fn a_key_the_storage_plane_refuses_is_a_bad_request_in_storages_words() {
    for error in [
        StorageError::Denied("key 'invoices/a.pdf' is outside this app's storage".into()),
        StorageError::Invalid("key must name an object".into()),
    ] {
        let storage_says = error.to_string();
        assert_eq!(
            lookup_refusal(error).to_string(),
            format!("LlmBadRequest: {storage_says}")
        );
    }
}

/// What is the platform's stays exactly what it was: no label, so a bucket
/// outage still pages.
#[test]
fn a_platform_storage_failure_is_not_labelled() {
    for error in [
        StorageError::S3("connection reset".into()),
        StorageError::Io("disk full".into()),
        StorageError::NotConfigured("no bucket".into()),
    ] {
        let storage_says = error.to_string();
        let seen = lookup_refusal(error).to_string();
        assert_eq!(seen, storage_says);
        assert!(!seen.contains("LlmBadRequest"), "{seen}");
    }
}
