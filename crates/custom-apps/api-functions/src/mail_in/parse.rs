//! A raw RFC 822 message as the function's input needs it (§3, §4 step 3):
//! sender, subject, the text and html bodies, and the attachments, each part
//! decoded. Pure: `mail-parser` in, plain structs out; nothing is stored here.
//!
//! A part larger than `max_part` keeps its size and name but no bytes, and the
//! intake lists it under `skipped` with `too_large` instead of storing it.

use std::collections::HashSet;

use mail_parser::{HeaderName, HeaderValue, MessageParser, MessagePart, PartKind};

/// One body (text or html).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Body {
    pub size: u64,
    /// `None` when the body is over the single-object limit.
    pub bytes: Option<Vec<u8>>,
}

/// One attachment (an inline image or a forwarded message included).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedAttachment {
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// `None` when the part is over the single-object limit.
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedMail {
    /// The first From address, lower-case.
    pub from: Option<String>,
    pub from_name: Option<String>,
    /// More than one From address or From header. DMARC is judged on one of
    /// them and this parser may read another, so the sender is not known.
    pub ambiguous_from: bool,
    /// A machine sent it: an out-of-office, a bounce, a mailing list. A
    /// function that answers mail must not answer this.
    pub auto_submitted: bool,
    pub subject: String,
    pub text: Option<Body>,
    pub html: Option<Body>,
    pub attachments: Vec<ParsedAttachment>,
}

/// Parse `raw`; `None` when it is not a message: nothing at all, or no
/// well-formed header among the ones a message carries ([`has_message_header`]).
/// `mail-parser` takes any bytes as a headerless body, so without that check
/// random bytes would parse and be held as `sender_not_allowed`, not answered
/// `unreadable`.
pub(crate) fn parse(raw: &[u8], max_part: usize) -> Option<ParsedMail> {
    let message = MessageParser::default().parse(raw)?;
    if !has_message_header(&message) {
        return None;
    }
    let sender = message.from().and_then(|list| list.first());
    let from = sender
        .as_ref()
        .and_then(|m| m.address())
        .map(|a| a.trim().to_lowercase())
        .filter(|a| !a.is_empty());
    let from_name = sender
        .as_ref()
        .and_then(|m| m.name())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    let text = body(
        message
            .text_body()
            .filter(|p| matches!(p.kind(), PartKind::Text)),
        max_part,
    );
    let html = body(
        message
            .html_body()
            .filter(|p| matches!(p.kind(), PartKind::Html)),
        max_part,
    );
    let mut seen = HashSet::new();
    let attachments = message
        .attachments()
        .chain(message.text_body())
        .chain(message.html_body())
        .filter(|p| is_binary(p) && seen.insert(p.id()))
        .map(|p| attachment(&p, max_part))
        .collect();
    Some(ParsedMail {
        from,
        from_name,
        ambiguous_from: has_several_senders(&message),
        auto_submitted: is_auto_submitted(&message),
        subject: message.subject().unwrap_or_default().trim().to_string(),
        text,
        html,
        attachments,
    })
}

/// Whether the message has at least one header named by the parser as one of
/// `From`, `Sender`, `To`, `Cc`, `Date`, `Subject`, `Message-ID` or `Received`
/// (never an `Other` name), with a value it could read.
fn has_message_header(message: &mail_parser::Message<'_>) -> bool {
    message.headers().into_iter().any(|h| {
        matches!(
            h.name(),
            HeaderName::From
                | HeaderName::Sender
                | HeaderName::To
                | HeaderName::Cc
                | HeaderName::Date
                | HeaderName::Subject
                | HeaderName::MessageId
                | HeaderName::Received
        ) && !matches!(h.value(), HeaderValue::Empty)
    })
}

/// Two From headers count even when one holds no address: receivers differ on
/// which they read.
fn has_several_senders(message: &mail_parser::Message<'_>) -> bool {
    let headers = message.headers();
    let mailboxes = message
        .all_from()
        .map(|from| from.mailboxes().count())
        .sum::<usize>();
    headers.all(HeaderName::From).count() > 1 || mailboxes > 1
}

/// RFC 3834's `Auto-Submitted` (anything but `no`), a list or bulk marker, or
/// the empty envelope sender a bounce has.
fn is_auto_submitted(message: &mail_parser::Message<'_>) -> bool {
    let headers = message.headers();
    let text = |name: HeaderName<'static>| {
        headers
            .get(name)
            .map(|h| String::from_utf8_lossy(h.raw_value()).trim().to_lowercase())
    };
    text(HeaderName::AutoSubmitted).is_some_and(|v| !v.starts_with("no"))
        || text(HeaderName::Other("Precedence".into()))
            .is_some_and(|v| matches!(v.as_str(), "bulk" | "junk" | "list" | "auto_reply"))
        || text(HeaderName::ReturnPath).is_some_and(|v| v == "<>")
        || headers.contains(HeaderName::ListId)
}

fn is_binary(part: &MessagePart<'_>) -> bool {
    matches!(
        part.kind(),
        PartKind::Binary | PartKind::InlineBinary | PartKind::Message(_)
    )
}

/// The body's parts joined, or `None` when there are none.
fn body<'m>(parts: impl Iterator<Item = MessagePart<'m>>, max_part: usize) -> Option<Body> {
    let mut joined: Vec<u8> = Vec::new();
    let mut size = 0u64;
    let mut any = false;
    for part in parts {
        let Some(text) = part.text() else { continue };
        if any {
            joined.extend_from_slice(b"\n\n");
            size += 2;
        }
        any = true;
        size += text.len() as u64;
        if size as usize <= max_part {
            joined.extend_from_slice(text.as_bytes());
        }
    }
    any.then(|| Body {
        size,
        bytes: (size as usize <= max_part).then_some(joined),
    })
}

fn attachment(part: &MessagePart<'_>, max_part: usize) -> ParsedAttachment {
    let nested = matches!(part.kind(), PartKind::Message(_));
    let name = part
        .attachment_name()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| if nested { "message.eml" } else { "attachment" }.to_string());
    let content_type = part
        .content_type()
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{sub}", ct.ctype()),
            None => ct.ctype().to_string(),
        })
        .unwrap_or_else(|| "application/octet-stream".to_string());
    // A forwarded message is its raw bytes; anything else is transfer-decoded.
    let size = if nested {
        part.raw_body().len()
    } else {
        part.decoded_len()
    };
    let bytes = (size <= max_part).then(|| {
        if nested {
            part.raw_body().to_vec()
        } else {
            part.decoded().into_owned()
        }
    });
    ParsedAttachment {
        name,
        content_type,
        size: size as u64,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: usize = 1024;

    fn plain() -> String {
        "From: Pat Lee <Pat@Costco.com>\r\nTo: acme--ap@mail.oxy.test\r\nSubject: Invoice 42\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nPlease pay.\r\n"
            .to_string()
    }

    /// 300 random bytes the intake once held as `sender_not_allowed` instead of answering `unreadable`.
    const RANDOM_BYTES: &[u8] = include_bytes!("testdata/random_300.bin");

    #[test]
    fn random_bytes_are_not_a_message() {
        assert!(parse(RANDOM_BYTES, MAX).is_none());
    }

    #[test]
    fn text_without_a_known_header_is_not_a_message() {
        // A colon line whose name is not one of the message headers, an empty line then text, and
        // a header name with no colon.
        for raw in [
            "X-Thing: yes\r\n\r\nbody\r\n",
            "hello: world\r\n",
            "\r\njust some text\r\n",
            "Subject without a colon\r\n\r\nbody\r\n",
            "\x00\x01\x02binary: \u{7f}\r\n",
        ] {
            assert!(parse(raw.as_bytes(), MAX).is_none(), "{raw:?}");
        }
    }

    #[test]
    fn each_known_header_alone_makes_a_message() {
        for raw in [
            "From: a@b.test\r\n\r\nx",
            "Sender: a@b.test\r\n\r\nx",
            "To: a@b.test\r\n\r\nx",
            "Cc: a@b.test\r\n\r\nx",
            "Date: Tue, 22 Dec 2026 10:00:00 +0000\r\n\r\nx",
            "Subject: Hi\r\n\r\nx",
            "Message-ID: <1@b.test>\r\n\r\nx",
            "Received: from a by b; Tue, 22 Dec 2026 10:00:00 +0000\r\n\r\nx",
        ] {
            assert!(parse(raw.as_bytes(), MAX).is_some(), "{raw:?}");
        }
    }

    #[test]
    fn a_plain_text_message() {
        let m = parse(plain().as_bytes(), MAX).expect("parses");
        assert_eq!(m.from.as_deref(), Some("pat@costco.com"));
        assert_eq!(m.from_name.as_deref(), Some("Pat Lee"));
        assert_eq!(m.subject, "Invoice 42");
        let text = m.text.expect("text");
        assert_eq!(
            String::from_utf8(text.bytes.unwrap()).unwrap().trim(),
            "Please pay."
        );
        assert!(
            m.html.is_none(),
            "no html part means no html, not a conversion"
        );
        assert!(m.attachments.is_empty());
    }

    #[test]
    fn an_html_only_message_has_no_text() {
        let raw =
            "From: a@b.test\r\nSubject: Hi\r\nContent-Type: text/html\r\n\r\n<p>Hello</p>\r\n";
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        assert!(
            m.text.is_none(),
            "an html-only message is not given a made-up text body"
        );
        let html = m.html.expect("html");
        assert!(
            String::from_utf8(html.bytes.unwrap())
                .unwrap()
                .contains("<p>Hello</p>")
        );
    }

    fn with_attachment(extra_parts: &str) -> String {
        format!(
            "From: a@b.test\r\nSubject: Files\r\nContent-Type: multipart/mixed; boundary=\"XX\"\r\n\r\n\
             --XX\r\nContent-Type: text/plain\r\n\r\nSee attached.\r\n{extra_parts}--XX--\r\n"
        )
    }

    #[test]
    fn a_pdf_attachment() {
        // "%PDF-1.4" in base64
        let raw = with_attachment(
            "--XX\r\nContent-Type: application/pdf; name=\"inv.pdf\"\r\n\
             Content-Disposition: attachment; filename=\"inv.pdf\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n",
        );
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        assert_eq!(m.attachments.len(), 1);
        let a = &m.attachments[0];
        assert_eq!(a.name, "inv.pdf");
        assert_eq!(a.content_type, "application/pdf");
        assert_eq!(a.size, 8);
        assert_eq!(a.bytes.as_deref(), Some(&b"%PDF-1.4"[..]));
        assert!(m.text.is_some());
    }

    #[test]
    fn an_inline_image_is_kept_as_an_attachment() {
        let raw = format!(
            "From: a@b.test\r\nSubject: Pic\r\nContent-Type: multipart/related; boundary=\"YY\"\r\n\r\n\
             --YY\r\nContent-Type: text/html\r\n\r\n<img src=\"cid:logo\">\r\n\
             --YY\r\nContent-Type: image/png; name=\"logo.png\"\r\nContent-ID: <logo>\r\n\
             Content-Disposition: inline; filename=\"logo.png\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n--YY--\r\n"
        );
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        assert!(m.html.is_some());
        assert_eq!(m.attachments.len(), 1, "{:?}", m.attachments);
        assert_eq!(m.attachments[0].name, "logo.png");
        assert_eq!(m.attachments[0].content_type, "image/png");
        assert_eq!(m.attachments[0].size, 6);
    }

    #[test]
    fn a_forwarded_message_is_an_attachment() {
        let raw = with_attachment(
            "--XX\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=\"fwd.eml\"\r\n\r\n\
             From: x@y.test\r\nSubject: Original\r\n\r\nOriginal body\r\n",
        );
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        assert_eq!(m.attachments.len(), 1, "{:?}", m.attachments);
        let a = &m.attachments[0];
        assert_eq!(a.content_type, "message/rfc822");
        assert!(a.size > 0);
        let bytes = a.bytes.as_ref().expect("stored");
        assert!(String::from_utf8_lossy(bytes).contains("Original body"));
        // the forwarded text is not mistaken for this message's body
        let text = m.text.expect("text");
        assert!(
            !String::from_utf8(text.bytes.unwrap())
                .unwrap()
                .contains("Original body")
        );
    }

    #[test]
    fn an_oversized_attachment_keeps_its_size_and_loses_its_bytes() {
        let big = "QUJD".repeat(1000); // 3000 bytes decoded
        let raw = with_attachment(&format!(
            "--XX\r\nContent-Type: video/quicktime; name=\"v.mov\"\r\n\
             Content-Disposition: attachment; filename=\"v.mov\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{big}\r\n"
        ));
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        let a = &m.attachments[0];
        assert_eq!(a.size, 3000);
        assert_eq!(a.bytes, None);
        assert_eq!(a.content_type, "video/quicktime");
    }

    #[test]
    fn a_part_without_a_name_gets_one() {
        let raw = with_attachment(
            "--XX\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment\r\n\r\nraw\r\n",
        );
        let m = parse(raw.as_bytes(), MAX).expect("parses");
        assert_eq!(m.attachments[0].name, "attachment");
    }

    /// Mail in the wild is not all UTF-8: a Windows-1252 euro sign (0x80) and a
    /// Shift_JIS name must reach the function as text, not as replacement marks.
    #[test]
    fn a_body_in_a_legacy_charset_is_decoded() {
        let mut raw = b"From: a@b.test\r\nSubject: Price\r\n\
            Content-Type: text/plain; charset=windows-1252\r\n\r\nTotal: \x80 12\r\n"
            .to_vec();
        let m = parse(&raw, MAX).expect("parses");
        let text = String::from_utf8(m.text.unwrap().bytes.unwrap()).unwrap();
        assert!(text.contains("Total: \u{20ac} 12"), "{text:?}");
        raw = b"From: a@b.test\r\nSubject: x\r\n\
            Content-Type: text/plain; charset=shift_jis\r\n\r\n\x93\xfa\x96\x7b\r\n"
            .to_vec();
        let m = parse(&raw, MAX).expect("parses");
        let text = String::from_utf8(m.text.unwrap().bytes.unwrap()).unwrap();
        assert!(text.contains("\u{65e5}\u{672c}"), "{text:?}");
    }

    #[test]
    fn bytes_that_are_not_a_message_are_unreadable() {
        for raw in [&b""[..], b"just some words, no headers at all"] {
            assert_eq!(parse(raw, MAX), None, "{:?}", String::from_utf8_lossy(raw));
        }
    }

    #[test]
    fn a_second_sender_anywhere_makes_the_sender_ambiguous() {
        for raw in [
            "From: ana@oxy.tech, eve@evil.test\r\nSubject: x\r\n\r\nb",
            "From: eve@evil.test\r\nFrom: ana@oxy.tech\r\nSubject: x\r\n\r\nb",
            "From: ana@oxy.tech\r\nSubject: x\r\nfrom: eve@evil.test\r\n\r\nb",
            "From: team: ana@oxy.tech, eve@evil.test;\r\nSubject: x\r\n\r\nb",
            "From: ana@oxy.tech\r\nFrom:\r\nSubject: x\r\n\r\nb",
        ] {
            let m = parse(raw.as_bytes(), MAX).expect("parses");
            assert!(m.ambiguous_from, "{raw:?}");
        }
        // One sender whose name merely looks like an address is one sender.
        let one = "From: \"eve@evil.test\" <ana@oxy.tech>\r\nSubject: x\r\n\r\nb";
        let m = parse(one.as_bytes(), MAX).expect("parses");
        assert!(!m.ambiguous_from);
        assert_eq!(m.from.as_deref(), Some("ana@oxy.tech"));
        assert!(!parse(plain().as_bytes(), MAX).unwrap().ambiguous_from);
    }

    #[test]
    fn mail_a_machine_sent_is_marked() {
        let with = |header: &str| {
            let raw = format!("From: a@b.test\r\n{header}\r\nSubject: x\r\n\r\nb");
            parse(raw.as_bytes(), MAX).expect("parses").auto_submitted
        };
        for header in [
            "Auto-Submitted: auto-replied",
            "Auto-Submitted: auto-generated; x=y",
            "Precedence: bulk",
            "Return-Path: <>",
            "List-Id: <orders.vendor.test>",
        ] {
            assert!(with(header), "{header}");
        }
        for header in ["Auto-Submitted: no", "Precedence: first-class", "X-A: b"] {
            assert!(!with(header), "{header}");
        }
    }

    #[test]
    fn a_message_with_no_sender_still_parses() {
        let m = parse(b"Subject: x\r\n\r\nbody\r\n", MAX).expect("parses");
        assert_eq!(m.from, None);
        assert_eq!(m.subject, "x");
    }
}
