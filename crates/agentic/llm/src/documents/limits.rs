//! The bounds each provider's documentation puts on the attachments of ONE
//! request. Pictures keep theirs in [`crate::images::ImageLimits`]; this adds
//! what is said of a PDF, and checks the two together.
//!
//! Like the picture bounds, the only ones applied: there is no budget of this
//! crate's own. Each constant names its page (read 2026-12-21).
//!
//! **Not checked: a PDF's page count.** Anthropic's page gives 600 pages (100
//! when the model's window is under 1M tokens), but counting pages needs a PDF
//! parser this workspace does not have, and the provider refuses a request
//! past it (a failed call of class `http`). OpenAI's page states no page
//! bound.

use super::{Attachment, PdfInput};
use crate::ImageInput;
use crate::images::{ImageLimits, ImageWire};

/// A megabyte as the providers' pages count one: the smaller reading, as in
/// the picture bounds.
const MB: usize = 1_000_000;

/// What one PDF adds to a request beside its base64: the JSON around it.
const PDF_ENVELOPE_BYTES: usize = 512;

/// The bounds a provider's documentation puts on the PDFs of one request.
/// `None` is a bound the provider does not state for a PDF itself: a request
/// carrying one is still held to the request size of its [`ImageLimits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentLimits {
    /// The largest one PDF may be, in bytes as stored.
    pub max_file_bytes: Option<usize>,
    /// The most the PDFs of one request may be together, in bytes as stored.
    pub max_total_bytes: Option<usize>,
}

/// Anthropic's wire: the request-size bound (128 MB, 20 MB on another host)
/// is the one on the PDF, and the picture bounds already carry it.
///
/// <https://platform.claude.com/docs/en/build-with-claude/pdf-support#check-pdf-requirements>:
/// "Maximum request size: 128 MB on the first-party Claude API (varies by
/// platform ...)", "Maximum pages per request: 600 (100 when the request's
/// context window is under 1M tokens)", "Both limits are on the entire
/// request payload, including any other content sent alongside PDFs."
const ANTHROPIC: DocumentLimits = DocumentLimits {
    max_file_bytes: None,
    max_total_bytes: None,
};

/// OpenAI's Responses API.
///
/// <https://developers.openai.com/api/docs/guides/pdf-files>: "each file must
/// be under 50 MB" and "The combined limit across all files in the request is
/// 50 MB". The page states no page or file count.
const OPENAI_RESPONSES: DocumentLimits = DocumentLimits {
    max_file_bytes: Some(50 * MB),
    max_total_bytes: Some(50 * MB),
};

/// A wire that takes no PDF has no bound to state.
const NONE: DocumentLimits = DocumentLimits {
    max_file_bytes: None,
    max_total_bytes: None,
};

impl DocumentLimits {
    pub(crate) fn of(wire: ImageWire) -> Self {
        match wire {
            ImageWire::Anthropic => ANTHROPIC,
            ImageWire::OpenAiResponses => OPENAI_RESPONSES,
            ImageWire::ChatCompletions => NONE,
        }
    }

    /// Whether ONE request can carry `attachments` beside `other_bytes` of
    /// text, under `images`' bounds (counted for every attachment: the
    /// provider's request size and count bounds cover pictures and PDFs
    /// alike) and these. `Err` names the bound it is past.
    pub(crate) fn check(
        &self,
        images: &ImageLimits,
        attachments: &[Attachment],
        other_bytes: usize,
    ) -> Result<(), String> {
        if attachments.len() > images.max_images {
            return Err(format!(
                "{} attachments in one request, past {}",
                attachments.len(),
                images.max_images
            ));
        }
        let pictures: Vec<&ImageInput> = attachments
            .iter()
            .filter_map(|a| match a {
                Attachment::Image(image) => Some(image),
                Attachment::Pdf(_) => None,
            })
            .collect();
        let pdfs: Vec<&PdfInput> = attachments
            .iter()
            .filter_map(|a| match a {
                Attachment::Pdf(pdf) => Some(pdf),
                Attachment::Image(_) => None,
            })
            .collect();
        let pdf_wire_bytes: usize = pdfs
            .iter()
            .map(|pdf| pdf.base64_len() + pdf.title().map_or(0, str::len) + PDF_ENVELOPE_BYTES)
            .sum();
        images.check(pictures, other_bytes + pdf_wire_bytes)?;
        self.check_pdfs(&pdfs)
    }

    fn check_pdfs(&self, pdfs: &[&PdfInput]) -> Result<(), String> {
        if let Some(max) = self.max_file_bytes
            && let Some(pdf) = pdfs.iter().find(|pdf| pdf.byte_len() > max)
        {
            return Err(format!(
                "a PDF of {} bytes is past the {max} one PDF may be",
                pdf.byte_len()
            ));
        }
        let total: usize = pdfs.iter().map(|pdf| pdf.byte_len()).sum();
        match self.max_total_bytes {
            Some(max) if total > max => Err(format!(
                "PDFs of {total} bytes together are past the {max} one request may carry"
            )),
            _ => Ok(()),
        }
    }
}
