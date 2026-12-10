//! The check an app-supplied notification link passes: a path inside the app,
//! nothing that could leave it. Where the link then lands per surface (the
//! inbox's relative path, an email's absolute URL) is `oxy_notifications::links`,
//! which needs the deployment's hosts.

/// Longest link accepted from an app.
pub const MAX_LINK_LEN: usize = 2048;

/// Check an app-supplied link: a path inside the app, nothing that could leave
/// it. `Err` is the reason, for the caller's `InvalidNotifyPayload`.
pub fn validate_app_link(link: &str) -> Result<(), &'static str> {
    if link.len() > MAX_LINK_LEN {
        return Err("`link` exceeds 2048 characters");
    }
    if !link.starts_with('/') || link.starts_with("//") || link.starts_with("/\\") {
        return Err("`link` must be a path inside the app, starting with `/` (e.g. \"/lists/42\")");
    }
    if link.chars().any(|c| c.is_control()) {
        return Err("`link` must not contain control characters");
    }
    // The link is appended to the app's own path, so a `..` segment would
    // climb out of it into another app or the product. Browsers read `\` as
    // `/` and `%2e` as `.`, so both count.
    if link.contains('\\') {
        return Err("`link` must not contain `\\`");
    }
    let path = link.split(['?', '#']).next().unwrap_or_default();
    let climbs = path.split('/').any(|seg| {
        let seg = seg.to_ascii_lowercase().replace("%2e", ".");
        seg == "." || seg == ".."
    });
    if climbs {
        return Err("`link` must stay inside the app: no `.` or `..` segments");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_link_is_a_path_inside_the_app() {
        assert!(validate_app_link("/lists/42?tab=overdue").is_ok());
        assert!(validate_app_link("/").is_ok());
        assert!(
            validate_app_link("/lists/v1.2?next=../x").is_ok(),
            "a query is not a path"
        );
        for bad in [
            "lists/42",
            "https://evil.example/",
            "//evil.example/x",
            "/\\evil.example",
            "javascript:alert(1)",
            "/a\nb",
            "/../../other-org/other-app/x",
            "/lists/../../x",
            "/%2e%2e/x",
            "/lists/%2E./x",
            "/./x",
            "/lists\\..\\x",
        ] {
            assert!(validate_app_link(bad).is_err(), "{bad} must be refused");
        }
        assert!(validate_app_link(&format!("/{}", "a".repeat(MAX_LINK_LEN))).is_err());
    }
}
