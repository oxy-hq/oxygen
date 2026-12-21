//! PDFs without a socket: each provider's message, the documented bounds, and
//! the words a model with no PDF input says. What a provider is really sent,
//! a refusal and the span are `http_tests`'.

use serde_json::json;

use super::wire::{message, recorded_message};
use super::*;
use crate::images::refusal::says_no_pdf_input;
use crate::images::tests::png;
use crate::images::{ImageLimits, ImageWire};

pub(crate) fn pdf(len: usize) -> PdfInput {
    let mut bytes = PDF_SIGNATURE.to_vec();
    bytes.resize(len.max(PDF_SIGNATURE.len()), b'x');
    PdfInput::new(bytes)
}

fn mixed() -> Vec<Attachment> {
    vec![
        Attachment::Pdf(pdf(9).titled("invoice")),
        Attachment::Image(ImageInput::png(png(10, 10, 30))),
        Attachment::Pdf(pdf(9)),
    ]
}

#[test]
fn anthropic_gets_a_document_block_with_its_title_in_the_order_given() {
    let attachments = mixed();
    let sent = message(ImageWire::Anthropic, "read", &attachments).unwrap();
    let Attachment::Pdf(first) = &attachments[0] else {
        unreachable!()
    };
    assert_eq!(
        sent["content"][0],
        json!({ "type": "document", "title": "invoice",
            "source": { "type": "base64", "media_type": "application/pdf", "data": first.base64() } })
    );
    assert_eq!(sent["content"][1]["type"], "image");
    assert_eq!(sent["content"][2]["type"], "document");
    assert!(sent["content"][2].get("title").is_none());
    assert_eq!(
        sent["content"][3],
        json!({ "type": "text", "text": "read" })
    );
}

#[test]
fn openai_responses_gets_an_input_file_with_a_data_url() {
    let attachments = mixed();
    let sent = message(ImageWire::OpenAiResponses, "read", &attachments).unwrap();
    let Attachment::Pdf(first) = &attachments[0] else {
        unreachable!()
    };
    assert_eq!(
        sent["content"][0],
        json!({ "type": "input_file", "filename": "invoice.pdf", "file_data": first.data_url() })
    );
    assert!(
        first
            .data_url()
            .starts_with("data:application/pdf;base64,JVBERi")
    );
    assert_eq!(sent["content"][2]["filename"], "document.pdf");
    assert_eq!(sent["content"][3]["type"], "input_text");
}

#[test]
fn a_pdf_titled_with_its_extension_is_not_renamed() {
    let titled = Attachment::Pdf(pdf(9).titled("Q3.PDF"));
    let sent = message(ImageWire::OpenAiResponses, "x", &[titled]).unwrap();
    assert_eq!(sent["content"][0]["filename"], "Q3.PDF");
}

#[test]
fn chat_completions_has_no_pdf_wire_but_takes_pictures() {
    assert!(message(ImageWire::ChatCompletions, "read", &mixed()).is_none());
    let pictures = [Attachment::Image(ImageInput::png(png(10, 10, 30)))];
    assert!(message(ImageWire::ChatCompletions, "read", &pictures).is_some());
}

#[test]
fn the_recorded_message_names_each_attachment_and_holds_no_bytes() {
    let attachments = mixed();
    let recorded = recorded_message("read", &attachments);
    assert_eq!(
        recorded["content"][0],
        json!({ "type": "document", "media_type": "application/pdf", "bytes": 9, "title": "invoice" })
    );
    let all = recorded.to_string();
    assert!(!all.contains("JVBERi"), "{all}");
}

#[test]
fn debug_never_shows_the_bytes() {
    let shown = format!("{:?}", pdf(40).titled("invoice"));
    assert!(shown.contains("bytes: 40"), "{shown}");
    assert!(!shown.contains("%PDF"), "{shown}");
}

fn images_limits() -> ImageLimits {
    ImageLimits {
        max_images: 3,
        max_image_base64_bytes: None,
        max_side_px: None,
        many_images: None,
        max_patches: None,
        max_request_bytes: Some(1000),
    }
}

#[test]
fn a_request_past_the_attachment_count_is_refused_naming_the_bound() {
    let four = vec![Attachment::Pdf(pdf(9)); 4];
    let why = DocumentLimits::of(ImageWire::Anthropic)
        .check(&images_limits(), &four, 0)
        .unwrap_err();
    assert_eq!(why, "4 attachments in one request, past 3");
}

#[test]
fn the_request_size_counts_the_pdfs_beside_the_pictures() {
    let big = [Attachment::Pdf(pdf(2000))];
    let why = DocumentLimits::of(ImageWire::Anthropic)
        .check(&images_limits(), &big, 0)
        .unwrap_err();
    assert!(why.contains("past the 1000 one request may be"), "{why}");
}

#[test]
fn openai_holds_a_pdf_and_all_of_them_to_50_mb() {
    let limits = DocumentLimits::of(ImageWire::OpenAiResponses);
    let roomy = ImageLimits {
        max_request_bytes: None,
        ..images_limits()
    };
    let one = [Attachment::Pdf(pdf(50_000_001))];
    let why = limits.check(&roomy, &one, 0).unwrap_err();
    assert!(why.contains("past the 50000000 one PDF may be"), "{why}");
    let two = [
        Attachment::Pdf(pdf(30_000_000)),
        Attachment::Pdf(pdf(30_000_000)),
    ];
    let why = limits.check(&roomy, &two, 0).unwrap_err();
    assert!(
        why.contains("past the 50000000 one request may carry"),
        "{why}"
    );
    let fits = [
        Attachment::Pdf(pdf(20_000_000)),
        Attachment::Pdf(pdf(20_000_000)),
    ];
    assert!(limits.check(&roomy, &fits, 0).is_ok());
}

#[test]
fn a_refusal_that_says_the_model_takes_no_pdf_is_read_as_one() {
    for said in [
        "This model does not support PDF input.",
        "input_file is not supported for this model",
        "PDF file input is unsupported by this deployment",
        "messages.0.content.0: Input tag 'document' found using 'type' does not match any of \
         the expected tags: 'text' (pdf)",
        "`messages[0].content` must be a string",
    ] {
        assert!(says_no_pdf_input(said), "{said}");
    }
}

#[test]
fn a_refusal_of_this_pdf_or_this_request_is_not() {
    for said in [
        "prompt is too long: 214015 tokens > 200000 maximum",
        "The PDF is too large: 120 pages > 100",
        "Could not process PDF",
        "document too large",
        "The file is not a valid PDF",
        "",
    ] {
        assert!(!says_no_pdf_input(said), "{said}");
    }
}
