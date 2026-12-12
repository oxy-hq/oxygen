//! `percent_decode` replaced `urlencoding::decode` (domain T0 prep: the
//! kernel does not take `urlencoding`). `urlencoding` stays a dev-dependency
//! as the oracle, so these tests compare the two byte for byte.

use super::percent_decode;

fn oracle(s: &str) -> Option<String> {
    urlencoding::decode(s)
        .ok()
        .map(|decoded| decoded.into_owned())
}

#[test]
fn reserved_and_unicode_characters_decode() {
    let cases = [
        // RFC 3986 gen-delims and sub-delims, encoded.
        ("%3A%2F%3F%23%5B%5D%40", ":/?#[]@"),
        ("%21%24%26%27%28%29%2A%2B%2C%3B%3D", "!$&'()*+,;="),
        ("%25%20", "% "),
        // Lower-case hex digits decode too.
        ("p%2fa%3d", "p/a="),
        // UTF-8, encoded: é, 日本, and a 4-byte emoji.
        ("caf%C3%A9", "café"),
        ("%E6%97%A5%E6%9C%AC", "日本"),
        ("%F0%9F%94%91", "🔑"),
        // Unicode left unencoded passes through.
        ("pässwörd", "pässwörd"),
        // `+` is not a space here (that is form encoding).
        ("a+b", "a+b"),
        // A `%` without two hex digits is kept literally.
        ("100%", "100%"),
        ("%4", "%4"),
        ("%zz", "%zz"),
        ("%4%41", "%4A"),
        ("%%41", "%A"),
    ];
    for (encoded, decoded) in cases {
        assert_eq!(percent_decode(encoded).unwrap(), decoded, "{encoded}");
        assert_eq!(oracle(encoded).as_deref(), Some(decoded), "{encoded}");
    }
}

#[test]
fn an_escape_that_is_not_utf8_is_an_error() {
    for encoded in ["%FF", "%C3", "ok%C3%28"] {
        assert!(percent_decode(encoded).is_err(), "{encoded}");
        assert!(oracle(encoded).is_none(), "{encoded}");
    }
}

/// Every string of up to four symbols over an alphabet built to hit the edge
/// cases (`%`, hex digits of both cases, non-hex letters, `+`, multi-byte
/// UTF-8) decodes exactly as `urlencoding` does, error or not.
#[test]
fn percent_decode_matches_urlencoding() {
    const ALPHABET: [&str; 14] = [
        "%", "0", "4", "9", "a", "F", "c", "3", "g", "z", "+", "é", "/", "%C3%A9",
    ];
    let mut level = vec![String::new()];
    let mut inputs = level.clone();
    for _ in 0..4 {
        level = level
            .iter()
            .flat_map(|prefix| {
                ALPHABET
                    .iter()
                    .map(move |symbol| format!("{prefix}{symbol}"))
            })
            .collect();
        inputs.extend(level.iter().cloned());
    }
    inputs.sort();
    inputs.dedup();
    assert!(
        inputs.len() > 10_000,
        "the corpus shrank to {}",
        inputs.len()
    );
    for input in &inputs {
        assert_eq!(percent_decode(input).ok(), oracle(input), "{input:?}");
    }
}
