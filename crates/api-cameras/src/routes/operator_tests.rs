use super::*;

#[test]
fn sh_squote_wraps_plain() {
    assert_eq!(sh_squote("Jetson Orin Nano"), "'Jetson Orin Nano'");
}

#[test]
fn sh_squote_escapes_embedded_single_quote() {
    // `Jim's Box` would otherwise close the quote and run the
    // tail unquoted. Standard POSIX trick: close, escaped-quote,
    // reopen.
    assert_eq!(sh_squote("Jim's Box"), "'Jim'\\''s Box'");
}

#[test]
fn render_install_command_quotes_label_with_apostrophe() {
    let cmd = render_install_command(
        Uuid::nil(),
        "secret-b64",
        "Jim's Box",
        Some("tskey-auth-doesnt-matter"),
    );
    // Whatever else is in the command, the label must be
    // contained inside a fully-closed single-quoted region.
    assert!(cmd.contains("--hardware-label 'Jim'\\''s Box'"));
}

#[test]
fn render_install_command_quotes_ts_authkey_with_metachars() {
    let cmd = render_install_command(
        Uuid::nil(),
        "secret-b64",
        "label",
        Some("tskey'-with-quote"),
    );
    assert!(cmd.contains("--ts-authkey 'tskey'\\''-with-quote'"));
}
