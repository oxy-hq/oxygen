//! A user message with pictures and PDFs, in each provider's own wire shape.
//!
//! The same order on every wire: each attachment as given, with its label
//! (a picture's) just before it, then the words. Attachments first is
//! Anthropic's own advice.

use serde_json::{Value, json};

use super::{Attachment, PDF_MIME, PdfInput};
use crate::images::ImageWire;
use crate::images::wire::{image_part, text_part, user};

/// A PDF part of a message on `wire`, or `None` when the wire has none:
///
/// - Anthropic Messages: a `document` block with a base64 `source`, and the
///   `title`, which "passed to the model"
///   (<https://platform.claude.com/docs/en/build-with-claude/pdf-support#option-2-base64-encoded-pdf-document>,
///   <https://platform.claude.com/docs/en/build-with-claude/citations>).
/// - OpenAI Responses: an `input_file` part with a `filename` and a
///   `file_data` data URL
///   (<https://developers.openai.com/api/docs/guides/pdf-files>).
/// - Chat Completions: none.
pub(crate) fn pdf_part(wire: ImageWire, pdf: &PdfInput) -> Option<Value> {
    match wire {
        ImageWire::Anthropic => {
            let mut block = json!({
                "type": "document",
                "source": { "type": "base64", "media_type": PDF_MIME, "data": pdf.base64() },
            });
            if let Some(title) = pdf.title() {
                block["title"] = json!(title);
            }
            Some(block)
        }
        ImageWire::OpenAiResponses => Some(json!({
            "type": "input_file",
            "filename": filename(pdf),
            "file_data": pdf.data_url(),
        })),
        ImageWire::ChatCompletions => None,
    }
}

/// The filename OpenAI's wire needs: the title, as a `.pdf` name.
fn filename(pdf: &PdfInput) -> String {
    match pdf.title() {
        Some(title) if title.to_ascii_lowercase().ends_with(".pdf") => title.to_string(),
        Some(title) => format!("{title}.pdf"),
        None => "document.pdf".to_string(),
    }
}

/// One user message that carries `attachments` and then `text` on `wire`;
/// `None` when a PDF is among them and the wire has none.
pub(crate) fn message(wire: ImageWire, text: &str, attachments: &[Attachment]) -> Option<Value> {
    let mut parts = Vec::with_capacity(attachments.len() * 2 + 1);
    for attachment in attachments {
        match attachment {
            Attachment::Image(image) => {
                if let Some(label) = image.label() {
                    parts.push(text_part(wire, label));
                }
                parts.push(image_part(wire, image));
            }
            Attachment::Pdf(pdf) => parts.push(pdf_part(wire, pdf)?),
        }
    }
    // A model refuses an empty text block, so attachments with no words go alone.
    if !text.is_empty() || parts.is_empty() {
        parts.push(text_part(wire, text));
    }
    Some(user(parts))
}

/// What the inference span records in place of the message: every
/// attachment named by kind, type, size and label, none of its bytes.
pub(crate) fn recorded_message(text: &str, attachments: &[Attachment]) -> Value {
    let mut content: Vec<Value> = attachments
        .iter()
        .map(|attachment| match attachment {
            Attachment::Image(image) => json!({
                "type": "image",
                "media_type": image.media_type().mime(),
                "bytes": image.byte_len(),
                "label": image.label(),
            }),
            Attachment::Pdf(pdf) => json!({
                "type": "document",
                "media_type": PDF_MIME,
                "bytes": pdf.byte_len(),
                "title": pdf.title(),
            }),
        })
        .collect();
    if !text.is_empty() || content.is_empty() {
        content.push(json!({ "type": "text", "text": text }));
    }
    user(content)
}
