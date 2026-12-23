//! Whether an attachment is one the platform will not hand to an app: a
//! program, or an archive that expands far past what it weighs. Pure, over the
//! name and the decoded bytes.
//!
//! The platform never opens an attachment, and the receiving service has
//! already scanned the message for viruses. This is the rule for what is left:
//! an app's function reads what it is given, often by handing it to a library
//! that expands it, and nobody mails an app a program on purpose.
//!
//! An archive is judged by what it *declares* (a zip's central directory, a
//! gzip's trailer), read without expanding anything. One that lies about its
//! sizes gets past; a reader that honours the declared size stops there.

/// The reason named in the function's `skipped` list for a program.
pub(super) const BLOCKED_TYPE: &str = "blocked_type";

/// The reason named for an archive that expands past [`MAX_EXPANDED_BYTES`] or
/// holds more than [`MAX_ARCHIVE_ENTRIES`] files.
pub(super) const ARCHIVE_TOO_LARGE: &str = "archive_too_large";

/// The most an archive may declare it expands to. A spreadsheet or a document
/// is a zip too, and a large real one is well under this.
const MAX_EXPANDED_BYTES: u64 = 200 * 1024 * 1024;

/// The most files an archive may hold.
const MAX_ARCHIVE_ENTRIES: usize = 10_000;

/// Extensions a computer runs when the file is opened, and disk images, which
/// carry one past a filter that looks at names.
const PROGRAM_EXTENSIONS: [&str; 32] = [
    "apk", "app", "bat", "cmd", "com", "cpl", "deb", "dll", "dmg", "exe", "hta", "iso", "jar",
    "js", "jse", "lnk", "msi", "msp", "pif", "pkg", "ps1", "reg", "rpm", "scr", "sh", "sys", "vbe",
    "vbs", "vhd", "vhdx", "wsf", "wsh",
];

/// Why the attachment `name` holding `bytes` is not stored, or `None` when it is.
pub(super) fn refusal(name: &str, bytes: &[u8]) -> Option<&'static str> {
    if is_program_name(name) || is_program(bytes) {
        return Some(BLOCKED_TYPE);
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return (gzip_expanded(bytes) > MAX_EXPANDED_BYTES).then_some(ARCHIVE_TOO_LARGE);
    }
    zip_refusal(bytes)
}

/// Whether a file of this name is a program. Trailing dots and spaces are
/// dropped first: Windows ignores them, so `invoice.exe.` is still one.
fn is_program_name(name: &str) -> bool {
    let name = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        PROGRAM_EXTENSIONS
            .iter()
            .any(|program| program.eq_ignore_ascii_case(ext))
    })
}

/// Whether the bytes are a program whatever they are called: a Windows PE, an
/// ELF, or a Mach-O.
fn is_program(bytes: &[u8]) -> bool {
    const MACH_O: [[u8; 4]; 5] = [
        [0xfe, 0xed, 0xfa, 0xce],
        [0xfe, 0xed, 0xfa, 0xcf],
        [0xce, 0xfa, 0xed, 0xfe],
        [0xcf, 0xfa, 0xed, 0xfe],
        [0xca, 0xfe, 0xba, 0xbe],
    ];
    bytes.starts_with(b"\x7fELF") || MACH_O.iter().any(|m| bytes.starts_with(m)) || is_pe(bytes)
}

/// `MZ` alone begins ordinary text too, so the PE header it points at is
/// checked as well.
fn is_pe(bytes: &[u8]) -> bool {
    bytes.starts_with(b"MZ")
        && u32_at(bytes, 0x3c).is_some_and(|at| {
            let at = at as usize;
            bytes.get(at..at.saturating_add(4)) == Some(b"PE\0\0".as_slice())
        })
}

/// What a gzip says it expands to (its last four bytes, modulo 4 GiB).
fn gzip_expanded(bytes: &[u8]) -> u64 {
    bytes
        .len()
        .checked_sub(4)
        .and_then(|at| u32_at(bytes, at))
        .map_or(0, u64::from)
}

/// A zip's central directory, read entry by entry: a program among its files,
/// too many files, or too much declared. Bytes that are not a zip, or whose
/// directory cannot be read, are not refused.
fn zip_refusal(bytes: &[u8]) -> Option<&'static str> {
    const ENTRY: &[u8] = b"PK\x01\x02";
    let mut at = zip_directory(bytes)?;
    let (mut expanded, mut entries) = (0u64, 0usize);
    while bytes.get(at..at.checked_add(4)?) == Some(ENTRY) {
        // A size of 0xFFFFFFFF says "see the zip64 record": over the limit
        // either way.
        expanded += u64::from(u32_at(bytes, at + 24)?);
        entries += 1;
        if expanded > MAX_EXPANDED_BYTES || entries > MAX_ARCHIVE_ENTRIES {
            return Some(ARCHIVE_TOO_LARGE);
        }
        let name_len = usize::from(u16_at(bytes, at + 28)?);
        let rest = usize::from(u16_at(bytes, at + 30)?) + usize::from(u16_at(bytes, at + 32)?);
        let name = bytes.get(at + 46..at + 46 + name_len)?;
        if is_program_name(&String::from_utf8_lossy(name)) {
            return Some(BLOCKED_TYPE);
        }
        at += 46 + name_len + rest;
    }
    None
}

/// Where a zip's central directory starts, from the record at its end.
fn zip_directory(bytes: &[u8]) -> Option<usize> {
    const END: &[u8] = b"PK\x05\x06";
    // The record is 22 bytes and a comment of at most 65,535.
    let from = bytes.len().saturating_sub(22 + 0xffff);
    let tail = bytes.get(from..)?;
    let end = from + tail.windows(END.len()).rposition(|w| w == END)?;
    Some(u32_at(bytes, end + 16)? as usize)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let b = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A zip of only a central directory: what [`refusal`] reads.
    fn zip(files: &[(&str, u32)]) -> Vec<u8> {
        let mut out = b"PK\x03\x04".to_vec();
        let start = out.len() as u32;
        for (name, expanded) in files {
            let mut entry = vec![0u8; 46];
            entry[..4].copy_from_slice(b"PK\x01\x02");
            entry[24..28].copy_from_slice(&expanded.to_le_bytes());
            entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend(entry);
            out.extend(name.as_bytes());
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[16..20].copy_from_slice(&start.to_le_bytes());
        out.extend(end);
        out
    }

    fn gzip(expanded: u32) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0];
        out.extend(expanded.to_le_bytes());
        out
    }

    fn pe() -> Vec<u8> {
        let mut out = vec![0u8; 0x44];
        out[..2].copy_from_slice(b"MZ");
        out[0x3c] = 0x40;
        out[0x40..0x44].copy_from_slice(b"PE\0\0");
        out
    }

    #[test]
    fn a_program_is_blocked_by_name_or_by_what_it_is() {
        for name in ["a.exe", "A.EXE", "invoice.pdf.scr", "x.exe. ", "run.js"] {
            assert_eq!(refusal(name, b"text"), Some(BLOCKED_TYPE), "{name}");
        }
        for bytes in [pe(), b"\x7fELF\x02".to_vec(), vec![0xcf, 0xfa, 0xed, 0xfe]] {
            assert_eq!(refusal("invoice.pdf", &bytes), Some(BLOCKED_TYPE));
        }
    }

    #[test]
    fn what_people_mail_an_app_is_stored() {
        for (name, bytes) in [
            ("invoice.pdf", b"%PDF-1.4".to_vec()),
            ("photo.jpg", vec![0xff, 0xd8, 0xff]),
            ("prices.csv", b"MZ-100,4.50".to_vec()),
            ("exe", b"a file called exe".to_vec()),
            ("empty", Vec::new()),
            ("book.xlsx", zip(&[("xl/worksheets/sheet1.xml", 40 << 20)])),
            ("orders.csv.gz", gzip(1 << 20)),
            ("broken.zip", b"PK\x03\x04 and nothing else".to_vec()),
        ] {
            assert_eq!(refusal(name, &bytes), None, "{name}");
        }
    }

    #[test]
    fn an_archive_is_judged_by_what_it_declares() {
        let big = 150 << 20;
        assert_eq!(
            refusal("a.zip", &zip(&[("one", big), ("two", big)])),
            Some(ARCHIVE_TOO_LARGE),
            "the files are added up"
        );
        assert_eq!(
            refusal("a.zip", &zip(&[("zip64", u32::MAX)])),
            Some(ARCHIVE_TOO_LARGE)
        );
        assert_eq!(
            refusal("a.csv.gz", &gzip(u32::MAX)),
            Some(ARCHIVE_TOO_LARGE)
        );
        assert_eq!(
            refusal("a.zip", &zip(&[("readme.txt", 1), ("setup.exe", 1)])),
            Some(BLOCKED_TYPE),
            "a program inside is still a program"
        );
        let many: Vec<(&str, u32)> = vec![("f", 0); MAX_ARCHIVE_ENTRIES + 1];
        assert_eq!(refusal("a.zip", &zip(&many)), Some(ARCHIVE_TOO_LARGE));
    }

    /// A limit is the most that is let through, not the first that is refused.
    #[test]
    fn an_archive_at_a_limit_is_stored_and_one_past_it_is_not() {
        let most = MAX_EXPANDED_BYTES as u32;
        assert_eq!(refusal("a.zip", &zip(&[("a", most - 1), ("b", 1)])), None);
        assert_eq!(
            refusal("a.zip", &zip(&[("a", most), ("b", 1)])),
            Some(ARCHIVE_TOO_LARGE)
        );
        assert_eq!(refusal("a.gz", &gzip(most)), None);
        assert_eq!(refusal("a.gz", &gzip(most + 1)), Some(ARCHIVE_TOO_LARGE));
        let many: Vec<(&str, u32)> = vec![("f", 0); MAX_ARCHIVE_ENTRIES];
        assert_eq!(refusal("a.zip", &zip(&many)), None);
    }

    /// Real archives carry an extra field and a comment on each entry, and a
    /// comment on the archive: a program after them is still found.
    #[test]
    fn a_program_behind_extra_fields_and_comments_is_found() {
        let mut bytes = b"PK\x03\x04".to_vec();
        let start = bytes.len() as u32;
        for (name, extra, comment) in [("readme.txt", 7u16, 5u16), ("setup.exe", 0, 0)] {
            let mut entry = vec![0u8; 46];
            entry[..4].copy_from_slice(b"PK\x01\x02");
            entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            entry[30..32].copy_from_slice(&extra.to_le_bytes());
            entry[32..34].copy_from_slice(&comment.to_le_bytes());
            bytes.extend(entry);
            bytes.extend(name.as_bytes());
            bytes.extend(vec![b'x'; usize::from(extra + comment)]);
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[16..20].copy_from_slice(&start.to_le_bytes());
        end[20..22].copy_from_slice(&u16::MAX.to_le_bytes());
        bytes.extend(end);
        bytes.extend(vec![b'c'; usize::from(u16::MAX)]);
        assert_eq!(refusal("a.zip", &bytes), Some(BLOCKED_TYPE));
    }

    proptest! {
        /// The bytes are a stranger's: nothing they say may panic the reader.
        #[test]
        fn no_bytes_panic(name in ".{0,20}", mut bytes in proptest::collection::vec(any::<u8>(), 0..400), magic in 0usize..5) {
            let head: &[u8] = [&b"PK\x03\x04"[..], b"MZ", b"\x1f\x8b", b"\x7fELF", b""][magic];
            bytes.splice(0..0, head.iter().copied());
            bytes.extend(b"PK\x05\x06");
            bytes.extend([0u8; 12]);
            bytes.extend([4, 0, 0, 0, 0, 0]);
            let _ = refusal(&name, &bytes);
        }

        #[test]
        fn a_zip_under_both_limits_is_never_too_large(sizes in proptest::collection::vec(0u32..1_000_000, 0..50)) {
            let files: Vec<(&str, u32)> = sizes.iter().map(|s| ("f.txt", *s)).collect();
            prop_assert_eq!(refusal("a.zip", &zip(&files)), None);
        }
    }
}
