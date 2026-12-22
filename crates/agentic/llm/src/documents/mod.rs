//! PDFs, beside pictures, on a **one-shot** completion
//! ([`LlmClient::complete_with_attachments`]).
//!
//! It keeps the promises of [`crate::images`], for the same reasons and in
//! the same words: no tool loop, no history, no change to [`LlmProvider`] or
//! to any call that exists. A user message carries attachments (pictures and
//! PDFs, in the order given) and then text, each provider is sent them in its
//! own wire shape, and one request is held to the bounds the provider's
//! documentation gives it.
//!
//! **Which providers take a PDF** is decided from the wire the provider
//! speaks ([`ImageWire`]): Anthropic, as a base64 `document` block; OpenAI's
//! Responses API, as an `input_file` part with a base64 data URL; the Chat
//! Completions wire none, because the backends that implement it (Ollama and
//! the like) are not documented to take one.
//!
//! **An attachment is never dropped silently.** A provider with no wire for
//! it, and a provider whose refusal says its model has none, both answer
//! [`AttachmentError::NotSupported`]; the words are never sent alone. A
//! request past a documented bound answers [`AttachmentError::LimitExceeded`]
//! and is not sent. Any other refusal is the failure of that call.
//!
//! **An attachment is never recorded.** The inference span names each by
//! kind, type and size, never its bytes, and a `private` request records no
//! prompt and no answer either. The error text never carries the provider's
//! words.
//!
//! [`LlmClient::complete_with_attachments`]: crate::LlmClient::complete_with_attachments
//! [`LlmProvider`]: crate::LlmProvider

mod limits;
pub(crate) mod wire;

#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod tests;

use std::fmt;

use base64::Engine as _;

pub use limits::DocumentLimits;

use crate::{ImageInput, LlmError};

/// What a PDF's bytes start with: "%PDF-".
pub const PDF_SIGNATURE: &[u8] = b"%PDF-";

/// The media type every provider's wire names a PDF by.
pub const PDF_MIME: &str = "application/pdf";

/// One PDF of a user message.
#[derive(Clone, PartialEq, Eq)]
pub struct PdfInput {
    bytes: Vec<u8>,
    title: Option<String>,
}

impl PdfInput {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes, title: None }
    }

    /// A name the model is told the document has (Anthropic's `title`, the
    /// filename on OpenAI's wire).
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The PDF's size in bytes, as it is stored.
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Its size as it travels: base64, four characters for every three bytes.
    pub fn base64_len(&self) -> usize {
        self.bytes.len().div_ceil(3) * 4
    }

    pub(crate) fn base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.bytes)
    }

    pub(crate) fn data_url(&self) -> String {
        format!("data:{PDF_MIME};base64,{}", self.base64())
    }
}

/// Never the bytes: a PDF can hold an org's data, and `Debug` ends up in
/// logs.
impl fmt::Debug for PdfInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PdfInput")
            .field("bytes", &self.bytes.len())
            .field("title", &self.title)
            .finish()
    }
}

/// What a user message carries before its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attachment {
    Image(ImageInput),
    Pdf(PdfInput),
}

impl Attachment {
    pub fn kind(&self) -> AttachmentKind {
        match self {
            Self::Image(_) => AttachmentKind::Picture,
            Self::Pdf(_) => AttachmentKind::Pdf,
        }
    }
}

/// Which kind of attachment a provider does not take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentKind {
    Picture,
    Pdf,
}

impl AttachmentKind {
    /// How a person is told: "PDFs", "pictures".
    pub fn plural(self) -> &'static str {
        match self {
            Self::Picture => "pictures",
            Self::Pdf => "PDFs",
        }
    }
}

/// Why [`LlmClient::complete_with_attachments`] did not answer.
///
/// [`LlmClient::complete_with_attachments`]: crate::LlmClient::complete_with_attachments
#[derive(Debug)]
pub enum AttachmentError {
    /// The provider takes no attachments of this kind: it has no wire for
    /// them, or its refusal of the request that carried them says its model
    /// has none. The same request without them may still be answered. A
    /// refusal that does not say so is [`Self::Llm`].
    NotSupported(AttachmentKind),
    /// The request is past a bound the provider documents; it was not sent.
    LimitExceeded(String),
    /// The response schema is one the provider's API would refuse; the
    /// request was not sent. The text names the schema's own properties.
    SchemaRefused(String),
    /// Any other failure of the call.
    Llm(LlmError),
}

impl fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSupported(kind) => write!(f, "{} not supported", kind.plural()),
            Self::LimitExceeded(why) => write!(f, "attachment limit exceeded: {why}"),
            Self::SchemaRefused(why) => f.write_str(why),
            Self::Llm(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for AttachmentError {}

impl From<LlmError> for AttachmentError {
    fn from(e: LlmError) -> Self {
        Self::Llm(e)
    }
}
