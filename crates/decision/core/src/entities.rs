//! The semantic member a decision's `entities` names.

/// `member` qualified against `view`: `view.member`, unless it already names a view
/// (`view.dim`), when it is kept as written.
pub fn qualify(view: &str, member: &str) -> String {
    match member.contains('.') {
        true => member.to_string(),
        false => format!("{view}.{member}"),
    }
}
