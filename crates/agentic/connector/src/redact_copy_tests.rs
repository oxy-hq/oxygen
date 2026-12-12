//! `agentic_core::connector` scrubs every `ConnectorError` with its own copy of
//! `oxy_config::redact` (the kernel takes no workspace crate). This crate sees
//! both, so it holds them equal: a fix to the original that is not copied over
//! fails here, not in a leaked credential.
//!
//! Two checks. The code itself must be identical (everything from the key list
//! to the original's tests), so a new key or any logic change fails even when
//! no text below exercises it. And the two must answer the same on the texts
//! below, through `ConnectorError::Other`'s `Display` (the message scrubbed and
//! nothing else), which observes the copy without making it public.

use agentic_core::connector::ConnectorError;
use oxy_config::redact::redact_credentials;

/// The original's code (its key list onward, without its tests) and the copy's
/// (its key list onward), which must be the same text.
fn code_of(original: &'static str, copy: &'static str) -> (&'static str, &'static str) {
    const START: &str = "/// Keys whose value";
    let from = |src: &'static str| &src[src.find(START).expect("the key list")..];
    let original = from(original);
    let original = &original[..original.find("#[cfg(test)]").expect("the tests")];
    (original.trim_end(), from(copy).trim_end())
}

#[test]
fn the_kernel_copy_is_the_original_code() {
    let (original, copy) = code_of(
        include_str!("../../../kernel/config/src/redact.rs"),
        include_str!("../../core/src/connector/redact.rs"),
    );
    assert!(
        original.contains("const SECRET_KEYS") && original.contains("fn redact_credentials"),
        "the scan lost the original's code"
    );
    assert!(
        original == copy,
        "agentic-core's connector/redact.rs is no longer a copy of oxy_config::redact: \
         copy the original's code (from its key list to its tests) over it"
    );
}

/// The original's own test texts, plus the shapes it documents.
const TEXTS: &[&str] = &[
    "ATTACH 'ducklake:postgres:user=ducklake password=synthetic-Pa55word host=db.internal \
     dbname=ducklake_catalog sslmode=require' AS ducklake (DATA_PATH 's3://b/')",
    "password=synthetic%2FPa55%40word host=x",
    "PASSWORD='synthetic Pa55 \\' word' host=x",
    "Password = \"synthetic Pa55\"",
    "CREATE OR REPLACE SECRET (TYPE postgres, PASSWORD 'synthetic-Pa55word')",
    "CREATE SECRET (TYPE s3, KEY_ID 'AKIA', SECRET 'Pa55''s', REGION 'x')",
    "CREATE SECRET (TYPE azure, ACCOUNT_KEY 'Pa55')",
    "mysql://reader:synthetic-Pa55word@db.internal:3306/sales",
    "postgres://u@h/db?sslmode=require&password=Pa55&x=1",
    "md:my_db?motherduck_token=Pa55.jwt",
    "password authentication failed for user \"ducklake\"",
    "Access denied for user 'r'@'h' (using password: YES)",
    "SELECT client_id, my_token_count FROM t WHERE x = 1",
    "CREATE SECRET (TYPE s3, PROVIDER credential_chain)",
    "https://example.com/path?page=2",
    "user@example.com wrote to s3://bucket/key",
    "naïve résumé — ünïcode",
    "password=Xy7,k9)Q;z&w host=h",
    "ATTACH 'postgres:password=''p w Pa55'' host=h' AS x",
    "password=''p\\''w Pa55'' host=h",
    "SELECT * FROM t WHERE token = '' AND x = 1",
    "CREATE SECRET (TYPE postgres, PASSWORD '')",
    "postgres://u:ab)cd@h/db",
    "postgres://u:p#w@h/db",
    "postgres://reader:p#w/x?y@db.internal/db x",
    "password=Pa55a x password=Pa55b SQL: password=Pa55c",
    "",
    "password",
    "password=",
    "password='unterminated",
    "a://b:c@",
    "://:@",
];

/// Every secret key, in every value shape, with text either side.
fn generated() -> Vec<String> {
    let keys = [
        "aws_secret_access_key",
        "secret_access_key",
        "private_key_passphrase",
        "motherduck_token",
        "refresh_token",
        "session_token",
        "access_token",
        "client_secret",
        "account_key",
        "AccountKey",
        "private_key",
        "sslpassword",
        "sas_token",
        "PASSWORD",
        "api_key",
        "apikey",
        "passwd",
        "secret",
        "token",
        "pwd",
        "my_token",
        "tokens",
    ];
    let values = [
        "=v", " = v", "='v w'", "=\"v w\"", " 'v w'", "=''v w''", "=''", " ''", "=", " v",
    ];
    let mut out = Vec::new();
    for key in keys {
        for value in values {
            out.push(format!("{key}{value}"));
            out.push(format!(
                "x {key}{value} host=h; scheme://u:p@h/{key}{value}"
            ));
        }
    }
    out
}

#[test]
fn the_kernel_copy_scrubs_exactly_as_the_original() {
    let texts = TEXTS.iter().map(|t| t.to_string()).chain(generated());
    for text in texts {
        let kernel = ConnectorError::Other(text.clone()).to_string();
        assert_eq!(kernel, redact_credentials(&text), "differs on {text:?}");
    }
}
