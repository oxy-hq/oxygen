//! The `document` and `image` blocks of a `ctx.llm.complete` request: a PDF or
//! a picture named by its key in the app's storage silo.
//!
//! The function names the object and the host reads it, so the bytes never
//! enter the isolate. Reading needs the function's `storage.read` capability
//! as well as `llm`, refused in `ctx.storage.get`'s own words. **What an object
//! is decided from its bytes**, never from the block's claim or the stored
//! content type: `%PDF-` for a document, an image signature for a picture.
//!
//! The only bounds checked here are the host's own: how many blocks one call
//! may carry ([`MAX_ATTACHMENTS`]) and how many bytes they are together
//! ([`MAX_ATTACHMENT_BYTES`], asked of the store's `head` before any object is
//! loaded, and held again against what each read returns). The provider's
//! documented ones are the model layer's, which knows the provider. **Nothing of an object is kept by this file:** its
//! errors name the key and what it must be, never a byte.

use oxy_shared::custom_apps_planes::storage::StorageError;
use serde_json::{Map, Value};

use super::{HostError, LlmAttachment, LlmAttachmentKind};

/// Document and image blocks one call may carry: the host's own bound, so a
/// loop of blocks cannot read the silo into memory without end.
pub(super) const MAX_ATTACHMENTS: usize = 10;

/// The most the objects of one call may be together, in bytes, so a call
/// cannot read the silo into memory without end. The host's own bound, below
/// every provider's request size.
pub(super) const MAX_ATTACHMENT_BYTES: u64 = 32 * 1024 * 1024;

/// What a block says its object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Claim {
    Document,
    Image,
}

/// A `document` or `image` block as the function wrote it, not yet read.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AttachmentRef {
    pub claim: Claim,
    pub key: String,
    pub title: Option<String>,
}

fn bad(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("LlmBadRequest: {why}"))
}

/// What a failed lookup is to the function. A key the storage plane refuses
/// (`Denied`, `Invalid`: another app's key, a `..` segment, a short key) is the
/// function's own argument error like every other block failure, so it opens
/// with the `LlmBadRequest` label, in storage's own words: an app matches on
/// the label, and the host-call classifier reads `bad_request` (no page)
/// instead of `denied`'s `permission_denied`. Every other failure is the
/// platform's and stays as `ctx.storage` words it, unlabelled.
pub(super) fn lookup_refusal(error: StorageError) -> HostError {
    match error {
        StorageError::Denied(_) | StorageError::Invalid(_) => bad(error),
        other => HostError::from(other.to_string()),
    }
}

/// The most a key or a title may be, as the object store's keys are.
const MAX_KEY_BYTES: usize = 1024;

impl AttachmentRef {
    /// A `document` or `image` block. `type_` is already known to be one.
    pub(super) fn parse(claim: Claim, block: &Map<String, Value>) -> Result<Self, HostError> {
        let name = if claim == Claim::Document {
            "document"
        } else {
            "image"
        };
        let key = block
            .get("storageKey")
            .and_then(Value::as_str)
            .filter(|k| !k.is_empty() && k.len() <= MAX_KEY_BYTES)
            .ok_or_else(|| {
                bad(format!(
                    "each {name} block needs a `storageKey`: a key in this app's storage, \
                     up to {MAX_KEY_BYTES} bytes"
                ))
            })?;
        let title = match block.get("title") {
            None | Some(Value::Null) => None,
            Some(Value::String(t)) if t.len() <= MAX_KEY_BYTES && claim == Claim::Document => {
                Some(t.clone())
            }
            Some(_) => {
                return Err(bad(
                    "`title` is a string of up to 1024 bytes, and only a document block has one",
                ));
            }
        };
        Ok(Self {
            claim,
            key: key.to_string(),
            title,
        })
    }

    /// This reference's object as an attachment, from its `bytes`, or why it
    /// is not what the block says.
    pub(super) fn attach(self, bytes: Vec<u8>) -> Result<LlmAttachment, HostError> {
        let key = &self.key;
        match self.claim {
            Claim::Document if bytes.starts_with(b"%PDF-") => Ok(LlmAttachment {
                kind: LlmAttachmentKind::Pdf,
                media_type: "application/pdf",
                bytes,
                title: self.title,
            }),
            Claim::Document => Err(bad(format!(
                "`{key}` is a document block, so it must be a PDF, and the stored bytes do \
                 not start with `%PDF-`"
            ))),
            Claim::Image => match image_type(&bytes) {
                Some(media_type) => Ok(LlmAttachment {
                    kind: LlmAttachmentKind::Picture,
                    media_type,
                    bytes,
                    title: None,
                }),
                None => Err(bad(format!(
                    "`{key}` is an image block, so it must be a PNG, JPEG, GIF or WebP \
                     picture, and the stored bytes are none of them"
                ))),
            },
        }
    }
}

/// The image type `bytes` open with: the signatures of the types the model
/// layer takes (`agentic_llm::ImageMediaType`).
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The objects of the function's storage silo, for `ctx.llm.complete`: the
/// same reads `ctx.storage.get` does, including an environment's fallback to
/// production's copy.
#[async_trait::async_trait]
pub(super) trait StoredObjects: Send + Sync {
    /// `Ok` when the function may read its storage; otherwise the refusal
    /// `ctx.storage.get` gives.
    fn may_read(&self) -> Result<(), HostError>;

    /// The size in bytes of the object at `key`, `None` when there is none:
    /// `ctx.storage.head`'s read, so no bytes are loaded.
    async fn size(&self, key: &str) -> Result<Option<u64>, HostError>;

    /// The bytes at `key`, `None` when there is no such object.
    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>, HostError>;
}

fn over_bound(total: u64) -> HostError {
    bad(format!(
        "the stored objects are {total} bytes together, past the {MAX_ATTACHMENT_BYTES} one call may carry"
    ))
}

/// Read each of `refs` as an attachment, in order. The capability is checked
/// first, whatever the keys are; then the size of every object is asked and
/// held to [`MAX_ATTACHMENT_BYTES`] before any is loaded; and an object that
/// has grown since is refused the same way, not trusted to its earlier size.
pub(super) async fn read_all(
    store: &dyn StoredObjects,
    refs: Vec<AttachmentRef>,
) -> Result<Vec<LlmAttachment>, HostError> {
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    store.may_read()?;
    let mut sizes = Vec::with_capacity(refs.len());
    for reference in &refs {
        let size = store
            .size(&reference.key)
            .await?
            .ok_or_else(|| bad(format!("no stored object at {}", reference.key)))?;
        sizes.push(size);
    }
    let total: u64 = sizes.iter().sum();
    if total > MAX_ATTACHMENT_BYTES {
        return Err(over_bound(total));
    }
    let mut attachments = Vec::with_capacity(refs.len());
    let mut loaded: u64 = 0;
    for (reference, size) in refs.into_iter().zip(sizes) {
        let bytes = store
            .read(&reference.key)
            .await?
            .ok_or_else(|| bad(format!("no stored object at {}", reference.key)))?;
        let len = bytes.len() as u64;
        loaded += len;
        if len > size || loaded > MAX_ATTACHMENT_BYTES {
            return Err(over_bound(loaded.max(total)));
        }
        attachments.push(reference.attach(bytes)?);
    }
    Ok(attachments)
}
